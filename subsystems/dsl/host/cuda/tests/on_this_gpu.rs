//! The guest's cuBLAS and cuDNN on NVIDIA's own for Windows, on the GPU of this computer. No guest runs: the guest's
//! libraries are in this process, and what they lend is its own memory. It needs the driver and the CUDA
//! Toolkit 12 (which has no cuDNN), or what the folder has that DSL_CUDA_STORE names: packages as DSL
//! fetches them, or the libraries themselves:
//!
//!     cargo test --release -p dsl-host-cuda --test on_this_gpu -- --ignored --nocapture --test-threads 1
#![cfg(windows)]

mod fake;

use cublas::calls::*;
use cudart::calls::*;
use cudnn::calls::*;
use dsl_cuda_calls::{Package, OF_BLAS, PACKAGES};
use dsl_host_cuda::{published, Opened};
use fake::{Here, Real, REAL};
use std::ffi::CString;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

fn load(file: PathBuf) -> usize {
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    // SAFETY: a path that ends with a zero, of a library as published.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), flags) };
    let why = std::io::Error::last_os_error();
    assert!(!module.is_null(), "{}: {why}", file.display());
    module as usize
}

fn find(module: usize, name: &str) -> *const () {
    let name = CString::new(name).unwrap();
    // SAFETY: a library that stays loaded, and a name.
    let found = unsafe { GetProcAddress(module as HMODULE, name.as_ptr().cast()) };
    found.map_or(std::ptr::null(), |found| found as *const ())
}

fn real_driver(name: &'static str) -> *const () {
    static DRIVER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let system = || dsl_host_cuda::service::system_folder().unwrap();
    find(
        *DRIVER.get_or_init(|| load(system().join("nvcuda.dll"))),
        name,
    )
}

fn real_package(package: &'static Package) -> Opened {
    let store = std::env::var_os("DSL_CUDA_STORE").map_or("none".into(), PathBuf::from);
    let fetched = published::fetched(&store).into_iter();
    let versions = fetched
        .filter(|one| one.name == package.name)
        .map(|one| one.version);
    // The Toolkit has them by the first two numbers.
    let versions = versions.chain((0..=9).rev().map(|minor| format!("12.{minor}.0")));
    let mut folders = versions.filter_map(|version| published::find(&store, package, &version));
    let has = |folder: &PathBuf| package.files.iter().all(|file| folder.join(file).is_file());
    let folder = (folders.next())
        .or_else(|| Some(store.clone()).filter(has))
        .unwrap_or_else(|| panic!("no {} on this computer", package.what));
    println!("{}: {}", package.what, folder.display());
    let modules: Vec<_> = (package.files.iter())
        .map(|file| load(folder.join(file)))
        .collect();
    Opened::Here(Box::new(move |name| {
        let mut found = modules.iter().map(|&module| find(module, name));
        found
            .find(|found| !found.is_null())
            .unwrap_or(std::ptr::null())
    }))
}

/// Microseconds of one 4x4 product when a program of the host calls cuBLAS itself, as the measure.
unsafe fn by_the_host_alone(a: u64, b: u64, c: u64) -> f64 {
    type Create = unsafe extern "C" fn(*mut u64) -> i32;
    type Destroy = unsafe extern "C" fn(u64) -> i32;
    type Numbers = *const f32;
    type Product = unsafe extern "C" fn(
        u64,
        u32,
        u32,
        i32,
        i32,
        i32,
        Numbers,
        u64,
        i32,
        u64,
        i32,
        Numbers,
        u64,
        i32,
    ) -> i32;
    let Opened::Here(mut find) = real_package(&PACKAGES[OF_BLAS as usize]) else {
        unreachable!("it was opened above")
    };
    let create: Create = std::mem::transmute(find("cublasCreate_v2"));
    let destroy: Destroy = std::mem::transmute(find("cublasDestroy_v2"));
    let product: Product = std::mem::transmute(find("cublasSgemm_v2"));
    let (mut handle, one) = (0, 1f32);
    assert_eq!(create(&mut handle), 0);
    let run = || {
        let result = product(handle, 0, 0, 4, 4, 4, &one, a, 4, b, 4, &one, c, 4);
        assert_eq!(result, 0);
    };
    run();
    let began = Instant::now();
    (0..2000).for_each(|_| run());
    let took = began.elapsed().as_secs_f64() * 1e6 / 2000.;
    // It waits for what the handle was asked for.
    assert_eq!(destroy(handle), 0);
    took
}

fn word(give: impl FnOnce(u64) -> i32) -> u64 {
    let mut word = 0u64;
    assert_eq!(give((&raw mut word) as u64), 0);
    word
}

/// Numbers between -1 and 1, the same every time.
fn numbers(count: usize, mut seed: u32) -> Vec<f32> {
    let next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 23) as f32 - 1.
    };
    std::iter::repeat_with(next).take(count).collect()
}

unsafe fn there(numbers: &[f32]) -> u64 {
    let size = size_of_val(numbers);
    let at = word(|to| cudaMalloc(to, size));
    assert_eq!(cudaMemcpyAsync(at, numbers.as_ptr() as u64, size, 1, 0), 0);
    at
}

unsafe fn here(at: u64, count: usize) -> Vec<f32> {
    let mut numbers = vec![0f32; count];
    let size = count * 4;
    assert_eq!(cudaMemcpy(numbers.as_mut_ptr() as u64, at, size, 2), 0);
    numbers
}

/// The product on the processor, column by column as cuBLAS has them.
fn product(a: &[f32], b: &[f32], [m, n, k]: [usize; 3]) -> Vec<f32> {
    let mut c = vec![0f64; m * n];
    for column in 0..n {
        for middle in 0..k {
            let factor = f64::from(b[middle + column * k]);
            for row in 0..m {
                c[row + column * m] += f64::from(a[row + middle * m]) * factor;
            }
        }
    }
    c.into_iter().map(|one| one as f32).collect()
}

fn near(got: &[f32], want: &[f32], what: &str) {
    let most = got.iter().zip(want).map(|(got, want)| (got - want).abs());
    let most = most.fold(0f32, f32::max);
    println!("{what}: at most {most:.2e} from the processor's");
    assert!(got.len() == want.len() && most < 2e-4, "{what}: {most}");
}

/// The guest's libraries on NVIDIA's of this computer.
fn begin() {
    let real = Real {
        driver: real_driver,
        package: real_package,
    };
    let _ = REAL.set(real);
    cuda::reach(Arc::new(Here {
        serves: fake::with_cuda,
    }));
    // SAFETY: a number.
    assert_eq!(unsafe { cudaSetDevice(0) }, 0);
}

#[test]
#[ignore = "it needs NVIDIA's GPU, driver and cuBLAS"]
fn lfr8_products_on_this_computers_gpu_are_those_of_the_processor() {
    const SHAPE: [usize; 3] = [300, 200, 260];
    let began = Instant::now();
    begin();
    println!("the runtime and a device: {:.0?}", began.elapsed());
    let [m, n, k] = SHAPE;
    let (a, b) = (numbers(m * k, 1), numbers(k * n, 2));
    let want = product(&a, &b, SHAPE);
    // SAFETY: memory and handles of this test.
    unsafe {
        let began = Instant::now();
        let handle = word(|to| cublasCreate_v2(to as *mut u8));
        println!("cuBLAS and a handle: {:.0?}", began.elapsed());
        let (at_a, at_b, at_c) = (there(&a), there(&b), there(&vec![9.; m * n]));
        let (one, zero) = (1f32, 0f32);
        let (alpha, beta) = ((&raw const one).cast(), (&raw const zero).cast());
        let [mi, ni, ki] = SHAPE.map(|size| size as i32);
        let gemm = |alpha, beta| {
            cublasSgemm_v2(
                handle, 0, 0, mi, ni, ki, alpha, at_a, mi, at_b, ki, beta, at_c, mi,
            )
        };
        assert_eq!(gemm(alpha, beta), 0);
        near(&here(at_c, m * n), &want, "sgemm");

        // With numbers that the device has, and a result there.
        let (there_one, there_zero, result) = (there(&[1.]), there(&[0.]), there(&[0.]));
        assert_eq!(cublasSetPointerMode_v2(handle, 1), 0);
        assert_eq!(gemm(there_one as *const u8, there_zero as *const u8), 0);
        near(&here(at_c, m * n), &want, "sgemm with the device's numbers");
        let count = m * k;
        let dot = |to| cublasSdot_v2(handle, count as i32, at_a, 1, at_a, 1, to);
        assert_eq!(dot(result as *mut u8), 0);
        let there_dot = here(result, 1)[0];
        assert_eq!(cublasSetPointerMode_v2(handle, 0), 0);
        let mut own_dot = 0f32;
        assert_eq!(dot((&raw mut own_dot).cast()), 0);
        let want_dot: f64 = a.iter().map(|one| f64::from(*one) * f64::from(*one)).sum();
        assert_eq!(there_dot, own_dot);
        assert!(
            (f64::from(own_dot) - want_dot).abs() < 0.1,
            "{own_dot} {want_dot}"
        );

        // As PyTorch asks for a batch of products, and as it asks cuBLASLt.
        let (alpha, beta) = (alpha as u64, beta as u64);
        let result = cublasGemmStridedBatchedEx(
            handle,
            0,
            0,
            mi,
            100,
            ki,
            alpha,
            at_a,
            0,
            mi,
            0,
            at_b,
            0,
            ki,
            ki as i64 * 100,
            beta,
            at_c,
            0,
            mi,
            mi as i64 * 100,
            2,
            68,
            0,
        );
        assert_eq!(result, 0);
        near(&here(at_c, m * n), &want, "two products in a batch");
        let desc = word(|to| cublasLtMatmulDescCreate(to as *mut u8, 68, 0));
        let layout = |rows: usize, columns: usize| {
            let make = |to: u64| {
                let to = to as *mut u8;
                cublasLtMatrixLayoutCreate(to, 0, rows as u64, columns as u64, rows as i64)
            };
            word(make)
        };
        let layouts = [layout(m, k), layout(k, n), layout(m, n)];
        let preference = word(|to| cublasLtMatmulPreferenceCreate(to as *mut u8));
        let (mut found, mut count) = ([0u64; 12], 0i32);
        let [of_a, of_b, of_c] = layouts;
        let result = cublasLtMatmulAlgoGetHeuristic(
            handle,
            desc,
            of_a,
            of_b,
            of_c,
            of_c,
            preference,
            1,
            found.as_mut_ptr().cast(),
            (&raw mut count).cast(),
        );
        assert_eq!((result, count), (0, 1));
        let size = found[8] as usize;
        let room = word(|to| cudaMalloc(to, size.max(1)));
        let algorithm = found.as_ptr().cast();
        let result = cublasLtMatmul(
            handle, desc, alpha, at_a, of_a, at_b, of_b, beta, at_c, of_c, at_c, of_c, algorithm,
            room, size, 0,
        );
        assert_eq!(result, 0);
        near(&here(at_c, m * n), &want, "a product of cuBLASLt");

        // How long a call takes, and how much the device does.
        let small = |count: i32| {
            let one = (&raw const one).cast();
            let result = cublasSgemm_v2(
                handle, 0, 0, count, count, count, one, at_a, count, at_b, count, one, at_c, count,
            );
            assert_eq!(result, 0);
        };
        small(4);
        assert_eq!(cudaDeviceSynchronize(), 0);
        let began = Instant::now();
        (0..2000).for_each(|_| small(4));
        let through = began.elapsed().as_secs_f64() * 1e6 / 2000.;
        assert_eq!(cudaDeviceSynchronize(), 0);
        let alone = by_the_host_alone(at_a, at_b, at_c);
        println!("SMALL PRODUCT 4x4, us until the call returns: {through:.1} by the guest, {alone:.1} by the host");
        const LARGE: usize = 4096;
        let memory = word(|to| cudaMalloc(to, LARGE * LARGE * 12));
        assert_eq!(cudaMemset(memory, 0, LARGE * LARGE * 12), 0);
        let part = |at: u64| memory + at * (LARGE * LARGE * 4) as u64;
        let side = LARGE as i32;
        let large = || {
            let (one, zero) = ((&raw const one).cast(), (&raw const zero).cast());
            let result = cublasSgemm_v2(
                handle,
                0,
                0,
                side,
                side,
                side,
                one,
                part(0),
                side,
                part(1),
                side,
                zero,
                part(2),
                side,
            );
            assert_eq!(result, 0);
        };
        large();
        assert_eq!(cudaDeviceSynchronize(), 0);
        let began = Instant::now();
        (0..10).for_each(|_| large());
        assert_eq!(cudaDeviceSynchronize(), 0);
        let work = 20. * (LARGE as f64).powi(3) / began.elapsed().as_secs_f64();
        println!("a {LARGE}x{LARGE} product: {:.2} TFLOPS", work / 1e12);
        for layout in layouts {
            assert_eq!(cublasLtMatrixLayoutDestroy(layout), 0);
        }
        assert_eq!(cublasLtMatmulPreferenceDestroy(preference), 0);
        assert_eq!(cublasLtMatmulDescDestroy(desc), 0);
        for memory in [memory, room] {
            assert_eq!(cudaFree(memory), 0);
        }
        assert_eq!(cublasDestroy_v2(handle), 0);
    }
}

/// Images, their channels, rows and columns; what comes of them; and the filters.
const IMAGES: [usize; 4] = [4, 8, 20, 24];
const RESULTS: [usize; 4] = [4, 16, 10, 12];
const FILTERS: [usize; 4] = [16, 8, 3, 3];

fn place([_, b, c, d]: [usize; 4], [i, j, k, l]: [usize; 4]) -> usize {
    ((i * b + j) * c + k) * d + l
}

/// Each number of the images with each of the filters that it meets, and the result it counts for: a step
/// of 2 and an edge of 1.
fn meet(mut pair: impl FnMut(usize, usize, usize)) {
    let [images, channels, rows, columns] = IMAGES;
    let [_, results, down, across] = RESULTS;
    for at in 0..images * results * down * across {
        let (l, k) = (at % across, at / across % down);
        let (j, i) = (at / across / down % results, at / across / down / results);
        for from in 0..channels * 9 {
            let (channel, y, x) = (from / 9, from / 3 % 3, from % 3);
            let (row, column) = (k * 2 + y, l * 2 + x);
            if (1..=rows).contains(&row) && (1..=columns).contains(&column) {
                pair(
                    place(IMAGES, [i, channel, row - 1, column - 1]),
                    place(FILTERS, [j, channel, y, x]),
                    at,
                );
            }
        }
    }
}

fn sum(count: usize, add: impl Fn(&mut [f64])) -> Vec<f32> {
    let mut sums = vec![0f64; count];
    add(&mut sums);
    sums.into_iter().map(|one| one as f32).collect()
}

fn count(shape: [usize; 4]) -> usize {
    shape.iter().product()
}

fn numbers_of<T: TryFrom<usize>>(shape: [usize; 4]) -> [T; 4] {
    shape.map(|one| T::try_from(one).ok().unwrap())
}

#[test]
#[ignore = "it needs NVIDIA's GPU, driver, cuBLAS and cuDNN"]
fn lfr8_layers_on_this_computers_gpu_are_those_of_the_processor() {
    begin();
    let (x, w) = (numbers(count(IMAGES), 1), numbers(count(FILTERS), 2));
    let dy = numbers(count(RESULTS), 3);
    let mul = |a: f32, b: f32| f64::from(a) * f64::from(b);
    let y = sum(count(RESULTS), |y| meet(|i, j, k| y[k] += mul(x[i], w[j])));
    let dx = sum(count(IMAGES), |dx| {
        meet(|i, j, k| dx[i] += mul(w[j], dy[k]))
    });
    let dw = sum(count(FILTERS), |dw| {
        meet(|i, j, k| dw[j] += mul(x[i], dy[k]))
    });
    // SAFETY: memory and descriptors of this test.
    unsafe {
        let began = Instant::now();
        let handle = word(|to| cudnnCreate(to as *mut u8));
        println!("cuDNN, cuBLAS and a handle: {:.0?}", began.elapsed());
        println!("cuDNN {}", cudnnGetVersion());
        let (at_x, at_w, at_dy) = (there(&x), there(&w), there(&dy));
        let result = there(&vec![9.; count(IMAGES).max(count(RESULTS))]);

        // By the older functions.
        let tensor = |shape: [usize; 4]| {
            let one = word(|to| cudnnCreateTensorDescriptor(to));
            let sizes = numbers_of::<i32>(shape);
            assert_eq!(
                cudnnSetTensorNdDescriptor(one, 0, 4, sizes.as_ptr() as u64, 0),
                0
            );
            one
        };
        let (of_x, of_y) = (tensor(IMAGES), tensor(RESULTS));
        let of_w = word(|to| cudnnCreateFilterDescriptor(to));
        let sizes = numbers_of::<i32>(FILTERS);
        assert_eq!(
            cudnnSetFilterNdDescriptor(of_w, 0, 0, 4, sizes.as_ptr() as u64),
            0
        );
        let layer = word(|to| cudnnCreateConvolutionDescriptor(to));
        let [ones, twos] = [[1i32, 1], [2, 2]];
        let (ones, twos) = (ones.as_ptr() as u64, twos.as_ptr() as u64);
        assert_eq!(
            cudnnSetConvolutionNdDescriptor(layer, 2, ones, twos, ones, 1, 0),
            0
        );
        let (one, zero) = (1f32, 0f32);
        let (alpha, beta) = ((&raw const one).cast(), (&raw const zero).cast());
        let room = |ask: &dyn Fn(*mut u8) -> i32| {
            let size = word(|to| ask(to as *mut u8)) as usize;
            (word(|to| cudaMalloc(to, size.max(1))), size)
        };
        let (mut found, mut perf) = (0i32, [0u32; 12]);
        let (to_found, to_perf) = ((&raw mut found).cast(), perf.as_mut_ptr().cast());
        let asked = cudnnGetConvolutionForwardAlgorithm_v7(
            handle, of_x, of_w, layer, of_y, 1, to_found, to_perf,
        );
        assert_eq!((asked, found), (0, 1));
        let algorithm = perf[0];
        println!("algorithm {algorithm}");
        let (work, size) = room(&|to| {
            cudnnGetConvolutionForwardWorkspaceSize(handle, of_x, of_w, layer, of_y, algorithm, to)
        });
        let forward = || {
            cudnnConvolutionForward(
                handle, alpha, of_x, at_x, of_w, at_w, layer, algorithm, work, size, beta, of_y,
                result,
            )
        };
        assert_eq!(forward(), 0);
        near(&here(result, y.len()), &y, "a convolution");
        assert_eq!(cudaDeviceSynchronize(), 0);
        let began = Instant::now();
        (0..500).for_each(|_| assert_eq!(forward(), 0));
        let took = began.elapsed().as_secs_f64() * 1e6 / 500.;
        println!("SMALL CONVOLUTION, us until the call returns: {took:.1} by the guest");

        let (work, size) = room(&|to| {
            cudnnGetConvolutionBackwardDataWorkspaceSize(handle, of_w, of_y, layer, of_x, 0, to)
        });
        let went = cudnnConvolutionBackwardData(
            handle, alpha, of_w, at_w, of_y, at_dy, layer, 0, work, size, beta, of_x, result,
        );
        assert_eq!(went, 0);
        near(&here(result, dx.len()), &dx, "its way back to the images");
        let (work, size) = room(&|to| {
            cudnnGetConvolutionBackwardFilterWorkspaceSize(handle, of_x, of_y, layer, of_w, 0, to)
        });
        let went = cudnnConvolutionBackwardFilter(
            handle, alpha, of_x, at_x, of_y, at_dy, layer, 0, work, size, beta, of_w, result,
        );
        assert_eq!(went, 0);
        near(&here(result, dw.len()), &dw, "its way back to the filters");

        // A normalisation, as a program that trains asks for it.
        let [images, channels, rows, columns] = IMAGES;
        let (scale, bias) = (numbers(channels, 4), numbers(channels, 5));
        let each = (images * rows * columns) as f64;
        let channel = |at: usize| at / rows / columns % channels;
        let mut means = vec![0f64; channels];
        (0..x.len()).for_each(|at| means[channel(at)] += f64::from(x[at]) / each);
        let mut spread = vec![0f64; channels];
        for (at, &one) in x.iter().enumerate() {
            spread[channel(at)] += (f64::from(one) - means[channel(at)]).powi(2) / each;
        }
        let want: Vec<f32> = (x.iter().enumerate())
            .map(|(at, &one)| {
                let c = channel(at);
                let normal = (f64::from(one) - means[c]) / (spread[c] + 1e-5).sqrt();
                (normal * f64::from(scale[c]) + f64::from(bias[c])) as f32
            })
            .collect();
        let of_scale = tensor([1, channels, 1, 1]);
        let (at_scale, at_bias) = (there(&scale), there(&bias));
        let [mean, variance, kept_mean, kept_variance] =
            [0; 4].map(|_: i32| there(&vec![0.; channels]));
        /// `CUDNN_BATCHNORM_SPATIAL`.
        const SPATIAL: u32 = 1;
        let (reserve, reserve_size) = room(&|to| {
            cudnnGetBatchNormalizationTrainingExReserveSpaceSize(handle, SPATIAL, 0, 0, of_x, to)
        });
        let (work, size) = room(&|to| {
            cudnnGetBatchNormalizationForwardTrainingExWorkspaceSize(
                handle, SPATIAL, 0, of_x, 0, of_x, of_scale, 0, to,
            )
        });
        let went = cudnnBatchNormalizationForwardTrainingEx(
            handle,
            SPATIAL,
            0,
            alpha,
            beta,
            of_x,
            at_x,
            0,
            0,
            of_x,
            result,
            of_scale,
            at_scale,
            at_bias,
            0.1,
            mean,
            variance,
            1e-5,
            kept_mean,
            kept_variance,
            0,
            work,
            size,
            reserve,
            reserve_size,
        );
        assert_eq!(went, 0);
        near(&here(result, want.len()), &want, "a normalisation");
        let want: Vec<f32> = means.iter().map(|mean| (mean * 0.1) as f32).collect();
        near(&here(mean, channels), &want, "its running mean");

        // The convolution again as PyTorch asks for it: a graph, and the plan that the library finds.
        /// Kinds of elements: a handle, a type, 64 bits, an address, a mode, a heuristic and a descriptor.
        const HANDLE: u32 = 0;
        const TYPE: u32 = 1;
        const WIDE: u32 = 3;
        const ADDRESS: u32 = 6;
        const MODE: u32 = 7;
        const HEURISTIC: u32 = 8;
        const PART: u32 = 15;
        let make = |kind| word(|to| cudnnBackendCreateDescriptor(kind, to as *mut u8));
        let set = |to, attribute, kind, values: &[u64]| {
            let values_at = values.as_ptr() as u64;
            let result =
                cudnnBackendSetAttribute(to, attribute, kind, values.len() as i64, values_at);
            assert_eq!(result, 0, "attribute {attribute}");
        };
        let whole = |one| {
            assert_eq!(cudnnBackendFinalize(one), 0);
            one
        };
        let node = |shape: [usize; 4], number: u64| {
            let one = make(17);
            let sizes = numbers_of::<u64>(shape);
            let [_, b, c, d] = sizes;
            set(one, 901, TYPE, &[0]);
            set(one, 902, WIDE, &sizes);
            set(one, 903, WIDE, &[b * c * d, c * d, d, 1]);
            set(one, 906, WIDE, &[number]);
            whole(one)
        };
        let nodes = [node(IMAGES, 1), node(FILTERS, 2), node(RESULTS, 3)];
        let shape = make(1);
        set(shape, 100, TYPE, &[0]);
        set(shape, 101, MODE, &[1]);
        for (attribute, value) in [(102, 1), (103, 2), (104, 1), (105, 1)] {
            set(shape, attribute, WIDE, &[value; 2]);
        }
        set(shape, 106, WIDE, &[2]);
        let operation = make(10);
        set(operation, 702, PART, &[whole(shape)]);
        set(operation, 704, PART, &nodes[..1]);
        set(operation, 703, PART, &nodes[1..2]);
        set(operation, 705, PART, &nodes[2..]);
        let graph = make(15);
        // Older ones ask for the handle here, and newer ones call it out of use.
        let at_handle = (&raw const handle) as u64;
        let taken = cudnnBackendSetAttribute(graph, 800, HANDLE, 1, at_handle);
        println!("a graph's handle: {taken}");
        set(graph, 801, PART, &[whole(operation)]);
        let search = make(4);
        set(search, 201, PART, &[whole(graph)]);
        set(search, 200, HEURISTIC, &[3]);
        whole(search);
        let ways = {
            let mut ways = 0i64;
            let to = (&raw mut ways) as u64;
            assert_eq!(cudnnBackendGetAttribute(search, 202, PART, 0, to, 0), 0);
            assert!(ways > 0);
            let mut found: Vec<u64> = (0..ways).map(|_| make(3)).collect();
            let at = found.as_mut_ptr() as u64;
            assert_eq!(cudnnBackendGetAttribute(search, 202, PART, ways, to, at), 0);
            found.truncate(ways as usize);
            found
        };
        println!("{} ways to do it", ways.len());
        let began = Instant::now();
        let plan = ways.iter().find_map(|&way| {
            let plan = make(5);
            set(plan, 400, HANDLE, &[handle]);
            set(plan, 401, PART, &[way]);
            (cudnnBackendFinalize(plan) == 0).then_some(plan)
        });
        let plan = plan.expect("a way that this GPU has");
        println!("a plan: {:.0?}", began.elapsed());
        let (mut size, mut got) = (0i64, 0i64);
        let (to_size, to_got) = ((&raw mut size) as u64, (&raw mut got) as u64);
        assert_eq!(
            cudnnBackendGetAttribute(plan, 402, WIDE, 1, to_got, to_size),
            0
        );
        let work = word(|to| cudaMalloc(to, (size as usize).max(1)));
        let run = || {
            let pack = make(16);
            set(pack, 1001, ADDRESS, &[at_x, at_w, result]);
            set(pack, 1000, WIDE, &[1, 2, 3]);
            set(pack, 1003, ADDRESS, &[work]);
            assert_eq!(cudnnBackendExecute(handle, plan, whole(pack)), 0);
            assert_eq!(cudnnBackendDestroyDescriptor(pack), 0);
        };
        run();
        near(&here(result, y.len()), &y, "a convolution as a graph");
        let began = Instant::now();
        (0..500).for_each(|_| run());
        let took = began.elapsed().as_secs_f64() * 1e6 / 500.;
        println!(
            "SMALL GRAPH, us until its addresses are set and it is begun: {took:.1} by the guest"
        );
        assert_eq!(cudaDeviceSynchronize(), 0);
        assert_eq!(cudnnDestroy(handle), 0);
    }
}
