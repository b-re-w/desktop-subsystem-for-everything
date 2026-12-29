//! The guest's cuBLAS on NVIDIA's own for Windows, on the GPU of this computer. No guest runs: the guest's
//! libraries are in this process, and what they lend is its own memory. It needs the driver and the CUDA
//! Toolkit 12, or packages that DSL fetched, in the folder DSL_CUDA_STORE names:
//!
//!     cargo test --release -p dsl-host-cuda --test on_this_gpu -- --ignored --nocapture
#![cfg(windows)]

mod fake;

use cublas::calls::*;
use cudart::calls::*;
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
    let folder = folders
        .next()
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

#[test]
#[ignore = "it needs NVIDIA's GPU, driver and cuBLAS"]
fn lfr8_products_on_this_computers_gpu_are_those_of_the_processor() {
    const SHAPE: [usize; 3] = [300, 200, 260];
    let real = Real {
        driver: real_driver,
        package: real_package,
    };
    assert!(REAL.set(real).is_ok());
    cuda::reach(Arc::new(Here {
        serves: fake::with_cuda,
    }));
    let [m, n, k] = SHAPE;
    let (a, b) = (numbers(m * k, 1), numbers(k * n, 2));
    let want = product(&a, &b, SHAPE);
    // SAFETY: memory and handles of this test.
    unsafe {
        let began = Instant::now();
        assert_eq!(cudaSetDevice(0), 0);
        println!("the runtime and a device: {:.0?}", began.elapsed());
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
