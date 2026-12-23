//! Nodes of graphs, and streams that are being captured.
//!
//! Every kind of node goes to the host as `CUgraphNodeParams`, whose addresses mean nothing
//! there: what they point at goes beside it, and the host puts its own addresses in.

use crate::callback::{self, Callback};
use crate::{copy, done, error, give, launch, list, wire, LINES};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

/// `CUgraphNodeType`.
mod kind {
    pub const KERNEL: u32 = 0;
    pub const COPY: u32 = 1;
    pub const HOST: u32 = 3;
    pub const SEMAPHORES: [u32; 2] = [8, 9];
    pub const ALLOCATE: u32 = 10;
    pub const OPERATIONS: u32 = 12;
    pub const CONDITIONAL: u32 = 13;
}

/// The words of `CUgraphNodeParams`: its type, and what the kind of node has from here on.
const WORDS: usize = 32;
const FIRST: usize = 2;

/// Where a kernel's node has its words, from the first on.
mod kernel {
    pub const FUNCTION: usize = 0;
    pub const PARAMETERS: usize = 5;
    pub const EXTRA: usize = 6;
    pub const KERNEL: usize = 7;
    /// The words of the older `CUDA_KERNEL_NODE_PARAMS` and of the newer one.
    pub const OLD: usize = 7;
    pub const NEW: usize = 9;
}

/// A node's description as the host gets it.
struct Node {
    params: [u64; WORDS],
    arguments: Vec<u8>,
    /// Arrays of the program's, with how many elements each has.
    operations: (u64, usize),
    access: (u64, usize),
    /// How many graphs a conditional node makes.
    graphs: usize,
}

impl Node {
    /// # Safety
    ///
    /// The description is one, and what it points at is there.
    unsafe fn new(mut params: [u64; WORDS]) -> Result<Self, i32> {
        let word = |params: &[u64; WORDS], at: usize| params[FIRST + at];
        let mut this = Self {
            params,
            arguments: Vec::new(),
            operations: (0, 0),
            access: (0, 0),
            graphs: 0,
        };
        // SAFETY: the caller's contract.
        unsafe {
            match params[0] as u32 {
                kind::KERNEL => {
                    let function = match word(&params, kernel::FUNCTION) {
                        0 => word(&params, kernel::KERNEL),
                        function => function,
                    };
                    let (parameters, extra) = (
                        word(&params, kernel::PARAMETERS),
                        word(&params, kernel::EXTRA),
                    );
                    this.arguments =
                        launch::with_arguments(function, parameters, extra, <[u8]>::to_vec)?;
                    params[FIRST + kernel::PARAMETERS] = 0;
                    params[FIRST + kernel::EXTRA] = 0;
                }
                kind::COPY => {
                    // Flags, a context, and the copy.
                    let copy = &mut params[FIRST + 2..FIRST + 2 + 25];
                    let there = copy::for_graph(copy.as_ptr().cast())?;
                    copy.copy_from_slice(&there);
                }
                kind::HOST => {
                    let (function, data) = (word(&params, 0), word(&params, 1));
                    if function == 0 {
                        return Err(error::INVALID_VALUE);
                    }
                    params[FIRST] = callback::number(Callback::Node(function, data))?;
                    params[FIRST + 1] = 0;
                }
                kind::ALLOCATE => {
                    // The pool's properties, then the devices that have access.
                    this.access = (word(&params, 11), word(&params, 12) as usize);
                    params[FIRST + 11] = 0;
                }
                kind::OPERATIONS => {
                    let count = word(&params, 1) as u32 as usize;
                    this.operations = (word(&params, 2), count);
                    params[FIRST + 2] = 0;
                }
                kind::CONDITIONAL => {
                    this.graphs = (word(&params, 1) >> 32) as usize;
                    params[FIRST + 2] = 0;
                }
                semaphores if kind::SEMAPHORES.contains(&semaphores) => {
                    return Err(LINES.unsupported("a graph's node of external semaphores"));
                }
                _ => {}
            }
        }
        this.params = params;
        Ok(this)
    }
}

/// `CUgraphNodeParams` with what an older function has for the kind of node.
///
/// # Safety
///
/// `from` is null or has `words`.
unsafe fn of(kind: u32, from: u64, words: usize) -> Result<[u64; WORDS], i32> {
    // SAFETY: the caller's contract.
    let from = unsafe { list::<u64>(from as *const u8, words) };
    if from.is_empty() {
        return Err(error::INVALID_VALUE);
    }
    let mut params = [0; WORDS];
    params[0] = u64::from(kind);
    params[FIRST..FIRST + words].copy_from_slice(from);
    Ok(params)
}

/// Where a new node goes.
#[derive(Clone, Copy)]
struct Place {
    node: u64,
    graph: u64,
    after: u64,
    edges: u64,
    count: usize,
}

/// Adds a node, and gives what the driver said in its description.
///
/// # Safety
///
/// The arrays have as many elements as the count says, and the description is whole.
unsafe fn add(place: Place, params: Result<[u64; WORDS], i32>) -> Result<[u64; WORDS], i32> {
    let given = params?;
    // SAFETY: the caller's contract.
    unsafe {
        let mut node = Node::new(given)?;
        let mut graphs = vec![0u64; node.graphs];
        let mut handle = 0u64;
        let result = wire::node_add(
            (&raw mut handle).cast(),
            place.graph,
            place.after as *const u8,
            place.edges as *const u8,
            place.count,
            node.params.as_mut_ptr().cast(),
            node.arguments.as_ptr(),
            node.arguments.len(),
            node.operations.0 as *const u8,
            node.operations.1,
            node.access.0 as *const u8,
            node.access.1,
            graphs.as_mut_ptr().cast(),
            graphs.len(),
        );
        if result != 0 {
            return Err(result);
        }
        give(place.node as *mut u8, handle);
        let mut told = given;
        match given[0] as u32 {
            // Where the memory will be.
            kind::ALLOCATE => told[FIRST + 14] = node.params[FIRST + 14],
            // The program reads the graphs from here on, for as long as it likes.
            kind::CONDITIONAL => {
                told[FIRST + 2] = Box::leak(graphs.into_boxed_slice()).as_ptr() as u64;
            }
            _ => {}
        }
        Ok(told)
    }
}

/// # Safety
///
/// As for [`add`].
unsafe fn added(place: Place, params: Result<[u64; WORDS], i32>) -> i32 {
    // SAFETY: the caller's contract.
    match unsafe { add(place, params) } {
        Ok(_) => 0,
        Err(error) => error,
    }
}

/// Changes a node, of an executable graph or of the graph itself (0).
///
/// # Safety
///
/// The description is whole.
unsafe fn set(executable: u64, node: u64, params: Result<[u64; WORDS], i32>) -> i32 {
    // SAFETY: the caller's contract.
    unsafe {
        let described = match params.and_then(|params| Node::new(params)) {
            Ok(described) => described,
            Err(error) => return error,
        };
        wire::node_set(
            executable,
            node,
            described.params.as_ptr().cast(),
            described.arguments.as_ptr(),
            described.arguments.len(),
            described.operations.0 as *const u8,
            described.operations.1,
        )
    }
}

/// What the program was given to read of a node, until it asks for the same again.
#[derive(Default)]
struct Read {
    /// In words, so that everything in it is aligned.
    beside: Vec<u64>,
    addresses: Vec<u64>,
}

static READ: Mutex<BTreeMap<u64, Read>> = Mutex::new(BTreeMap::new());

fn read() -> MutexGuard<'static, BTreeMap<u64, Read>> {
    READ.lock().unwrap_or_else(|held| held.into_inner())
}

/// What a node is, as its kind's own description from the first word on.
fn get(node: u64, kind: u32) -> Result<[u64; WORDS - FIRST], i32> {
    let (mut params, mut beside, mut size) = ([0u64; WORDS], Vec::<u64>::new(), 0usize);
    loop {
        let room = beside.len() * 8;
        size = size.max(room);
        // SAFETY: room for the description, and for as many bytes as `size` says.
        let result = unsafe {
            wire::node_get(
                node,
                kind,
                params.as_mut_ptr().cast(),
                if room == 0 {
                    std::ptr::null_mut()
                } else {
                    beside.as_mut_ptr().cast()
                },
                (&raw mut size).cast(),
            )
        };
        if result != 0 {
            return Err(result);
        }
        if size <= room {
            break;
        }
        beside.resize(size.div_ceil(8), 0);
    }
    let mut kept = read();
    let read = kept.entry(node).or_default();
    read.beside = beside;
    let at = read.beside.as_ptr() as u64;
    let words = &mut params[FIRST..];
    match kind {
        kind::KERNEL => {
            // SAFETY: the bytes the host gave.
            let whole = unsafe { list::<u8>(at as *const u8, size) };
            let function = match words[kernel::FUNCTION] {
                0 => words[kernel::KERNEL],
                function => function,
            };
            read.addresses = launch::addresses(function, whole)?;
            words[kernel::PARAMETERS] = read.addresses.as_ptr() as u64;
            words[kernel::EXTRA] = 0;
        }
        kind::HOST => match callback::of(words[0]) {
            Some(Callback::Node(function, data)) => (words[0], words[1]) = (function, data),
            _ => return Err(error::INVALID_HANDLE),
        },
        kind::ALLOCATE => words[11] = at,
        kind::OPERATIONS => words[2] = at,
        _ => {}
    }
    Ok(std::array::from_fn(|word| words[word]))
}

/// # Safety
///
/// `to` is null or has room for as many words.
unsafe fn got(node: u64, kind: u32, to: u64, words: usize) -> i32 {
    if to == 0 {
        return error::INVALID_VALUE;
    }
    match get(node, kind) {
        Ok(params) => {
            // SAFETY: the caller's contract.
            unsafe {
                std::ptr::copy_nonoverlapping(params.as_ptr(), to as *mut u64, words);
            }
            0
        }
        Err(error) => error,
    }
}

/// How many words the older functions have for a node that runs a function, one with operations,
/// and one that allocates.
const HOST_WORDS: usize = 2;
const OPERATION_WORDS: usize = 4;
const ALLOCATE_WORDS: usize = 15;

/// The nodes a captured stream goes on from, for the program to read until it asks again.
type Captured = BTreeMap<u64, (Vec<u64>, Vec<u64>)>;
static CAPTURED: Mutex<Captured> = Mutex::new(BTreeMap::new());

/// Where the parts of a capture's state go.
struct Capture {
    status: u64,
    id: u64,
    graph: u64,
    nodes: u64,
    edges: u64,
    count: u64,
}

/// # Safety
///
/// Each place is null or has room.
unsafe fn captured(stream: u64, own: bool, to: &Capture) -> i32 {
    let (mut status, mut id, mut graph) = (0u32, 0u64, 0u64);
    let (mut nodes, mut edges) = (vec![0u64; 16], vec![0u64; 16]);
    let mut count;
    loop {
        count = nodes.len();
        // SAFETY: words, and arrays with as many elements as `count` says.
        done!(unsafe {
            wire::capture(
                stream,
                u32::from(own),
                (&raw mut status).cast(),
                (&raw mut id).cast(),
                (&raw mut graph).cast(),
                nodes.as_mut_ptr().cast(),
                edges.as_mut_ptr().cast(),
                (&raw mut count).cast(),
            )
        });
        let whole = count <= nodes.len();
        nodes.resize(count, 0);
        edges.resize(count, 0);
        if whole {
            break;
        }
    }
    /// `CUDA_ERROR_LOSSY_QUERY`: the edges say something and there is no room to say it.
    const LOSSY: i32 = 911;
    if to.nodes != 0 && to.edges == 0 && edges.iter().any(|&edge| edge != 0) {
        return LOSSY;
    }
    let mut kept = CAPTURED.lock().unwrap_or_else(|held| held.into_inner());
    let kept = kept.entry(stream).or_default();
    *kept = (nodes, edges);
    // SAFETY: the caller's contract.
    unsafe {
        give(to.status as *mut u8, status);
        give(to.id as *mut u8, id);
        give(to.graph as *mut u8, graph);
        give(to.nodes as *mut u8, kept.0.as_ptr());
        give(to.edges as *mut u8, kept.1.as_ptr());
        give(to.count as *mut u8, count);
    }
    0
}

/// The exported functions.
#[allow(
    non_snake_case,
    clippy::missing_safety_doc,
    clippy::too_many_arguments,
    unsafe_op_in_unsafe_fn
)]
pub mod exports {
    use super::*;

    unsafe fn whole(params: u64) -> Result<[u64; WORDS], i32> {
        if params == 0 {
            return Err(error::INVALID_VALUE);
        }
        Ok((params as *const [u64; WORDS]).read_unaligned())
    }

    pub unsafe fn cuGraphAddNode_v2(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        dependencyData: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        let place = Place {
            node: phGraphNode,
            graph: hGraph,
            after: dependencies,
            edges: dependencyData,
            count: numDependencies,
        };
        match add(place, whole(nodeParams)) {
            Ok(told) => {
                give(nodeParams as *mut u8, told);
                0
            }
            Err(error) => error,
        }
    }

    pub unsafe fn cuGraphAddNode(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        cuGraphAddNode_v2(
            phGraphNode,
            hGraph,
            dependencies,
            0,
            numDependencies,
            nodeParams,
        )
    }

    pub unsafe fn cuGraphNodeSetParams(hNode: u64, nodeParams: u64) -> i32 {
        set(0, hNode, whole(nodeParams))
    }

    pub unsafe fn cuGraphExecNodeSetParams(hGraphExec: u64, hNode: u64, nodeParams: u64) -> i32 {
        if hGraphExec == 0 {
            return error::INVALID_HANDLE;
        }
        set(hGraphExec, hNode, whole(nodeParams))
    }

    fn place(node: u64, graph: u64, after: u64, count: usize) -> Place {
        Place {
            node,
            graph,
            after,
            edges: 0,
            count,
        }
    }

    pub unsafe fn cuGraphAddKernelNode_v2(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        let place = place(phGraphNode, hGraph, dependencies, numDependencies);
        added(place, of(kind::KERNEL, nodeParams, kernel::NEW))
    }

    pub unsafe fn cuGraphAddKernelNode(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        let place = place(phGraphNode, hGraph, dependencies, numDependencies);
        added(place, of(kind::KERNEL, nodeParams, kernel::OLD))
    }

    pub unsafe fn cuGraphKernelNodeGetParams_v2(hNode: u64, nodeParams: u64) -> i32 {
        got(hNode, kind::KERNEL, nodeParams, kernel::NEW)
    }

    pub unsafe fn cuGraphKernelNodeGetParams(hNode: u64, nodeParams: u64) -> i32 {
        got(hNode, kind::KERNEL, nodeParams, kernel::OLD)
    }

    pub unsafe fn cuGraphKernelNodeSetParams_v2(hNode: u64, nodeParams: u64) -> i32 {
        set(0, hNode, of(kind::KERNEL, nodeParams, kernel::NEW))
    }

    pub unsafe fn cuGraphKernelNodeSetParams(hNode: u64, nodeParams: u64) -> i32 {
        set(0, hNode, of(kind::KERNEL, nodeParams, kernel::OLD))
    }

    pub unsafe fn cuGraphExecKernelNodeSetParams_v2(
        hGraphExec: u64,
        hNode: u64,
        nodeParams: u64,
    ) -> i32 {
        set(hGraphExec, hNode, of(kind::KERNEL, nodeParams, kernel::NEW))
    }

    pub unsafe fn cuGraphExecKernelNodeSetParams(
        hGraphExec: u64,
        hNode: u64,
        nodeParams: u64,
    ) -> i32 {
        set(hGraphExec, hNode, of(kind::KERNEL, nodeParams, kernel::OLD))
    }

    pub unsafe fn cuGraphAddHostNode(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        let place = place(phGraphNode, hGraph, dependencies, numDependencies);
        added(place, of(kind::HOST, nodeParams, HOST_WORDS))
    }

    pub unsafe fn cuGraphHostNodeGetParams(hNode: u64, nodeParams: u64) -> i32 {
        got(hNode, kind::HOST, nodeParams, HOST_WORDS)
    }

    pub unsafe fn cuGraphHostNodeSetParams(hNode: u64, nodeParams: u64) -> i32 {
        set(0, hNode, of(kind::HOST, nodeParams, HOST_WORDS))
    }

    pub unsafe fn cuGraphExecHostNodeSetParams(
        hGraphExec: u64,
        hNode: u64,
        nodeParams: u64,
    ) -> i32 {
        set(hGraphExec, hNode, of(kind::HOST, nodeParams, HOST_WORDS))
    }

    pub unsafe fn cuGraphAddBatchMemOpNode(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        let place = place(phGraphNode, hGraph, dependencies, numDependencies);
        added(place, of(kind::OPERATIONS, nodeParams, OPERATION_WORDS))
    }

    pub unsafe fn cuGraphBatchMemOpNodeGetParams(hNode: u64, nodeParams_out: u64) -> i32 {
        got(hNode, kind::OPERATIONS, nodeParams_out, OPERATION_WORDS)
    }

    pub unsafe fn cuGraphBatchMemOpNodeSetParams(hNode: u64, nodeParams: u64) -> i32 {
        set(0, hNode, of(kind::OPERATIONS, nodeParams, OPERATION_WORDS))
    }

    pub unsafe fn cuGraphExecBatchMemOpNodeSetParams(
        hGraphExec: u64,
        hNode: u64,
        nodeParams: u64,
    ) -> i32 {
        let params = of(kind::OPERATIONS, nodeParams, OPERATION_WORDS);
        set(hGraphExec, hNode, params)
    }

    pub unsafe fn cuGraphAddMemAllocNode(
        phGraphNode: u64,
        hGraph: u64,
        dependencies: u64,
        numDependencies: usize,
        nodeParams: u64,
    ) -> i32 {
        let place = place(phGraphNode, hGraph, dependencies, numDependencies);
        match add(place, of(kind::ALLOCATE, nodeParams, ALLOCATE_WORDS)) {
            Ok(told) => {
                let at = nodeParams as *mut u64;
                give(at.add(ALLOCATE_WORDS - 1).cast(), told[FIRST + 14]);
                0
            }
            Err(error) => error,
        }
    }

    pub unsafe fn cuGraphMemAllocNodeGetParams(hNode: u64, params_out: u64) -> i32 {
        got(hNode, kind::ALLOCATE, params_out, ALLOCATE_WORDS)
    }

    /// Has the host get a copy whose addresses are its own.
    unsafe fn with_copy(copy: *const u8, call: impl FnOnce(*const u8) -> i32) -> i32 {
        if copy.is_null() {
            return error::INVALID_VALUE;
        }
        match copy::for_graph(copy) {
            Ok(copy) => call(copy.as_ptr().cast()),
            Err(error) => error,
        }
    }

    pub unsafe fn cuGraphAddMemcpyNode(
        phGraphNode: *mut u8,
        hGraph: u64,
        dependencies: *const u8,
        numDependencies: usize,
        copyParams: *const u8,
        ctx: u64,
    ) -> i32 {
        with_copy(copyParams, |copy| {
            wire::cuGraphAddMemcpyNode(
                phGraphNode,
                hGraph,
                dependencies,
                numDependencies,
                copy,
                ctx,
            )
        })
    }

    pub unsafe fn cuGraphMemcpyNodeGetParams(hNode: u64, nodeParams: *mut u8) -> i32 {
        done!(wire::cuGraphMemcpyNodeGetParams(hNode, nodeParams));
        copy::from_graph(nodeParams);
        0
    }

    pub unsafe fn cuGraphMemcpyNodeSetParams(hNode: u64, nodeParams: *const u8) -> i32 {
        with_copy(nodeParams, |copy| {
            wire::cuGraphMemcpyNodeSetParams(hNode, copy)
        })
    }

    pub unsafe fn cuGraphExecMemcpyNodeSetParams(
        hGraphExec: u64,
        hNode: u64,
        copyParams: *const u8,
        ctx: u64,
    ) -> i32 {
        with_copy(copyParams, |copy| {
            wire::cuGraphExecMemcpyNodeSetParams(hGraphExec, hNode, copy, ctx)
        })
    }

    pub unsafe fn cuGraphDebugDotPrint(hGraph: u64, path: u64, flags: u32) -> i32 {
        if path == 0 {
            return error::INVALID_VALUE;
        }
        let mut text = Vec::new();
        loop {
            let mut size = text.len();
            let to: *mut u8 = text.as_mut_ptr();
            done!(wire::graph_text(hGraph, flags, to, (&raw mut size).cast()));
            let whole = size <= text.len();
            text.resize(size, 0);
            if whole {
                break;
            }
        }
        match std::fs::write(crate::image::path_of(path), text) {
            Ok(()) => 0,
            Err(_) => error::OPERATING_SYSTEM,
        }
    }

    pub unsafe fn cuStreamGetCaptureInfo_v3(
        hStream: u64,
        captureStatus_out: u64,
        id_out: u64,
        graph_out: u64,
        dependencies_out: u64,
        edgeData_out: u64,
        numDependencies_out: u64,
        own: bool,
    ) -> i32 {
        let to = Capture {
            status: captureStatus_out,
            id: id_out,
            graph: graph_out,
            nodes: dependencies_out,
            edges: edgeData_out,
            count: numDependencies_out,
        };
        captured(hStream, own, &to)
    }

    pub unsafe fn cuStreamGetCaptureInfo_v2(
        hStream: u64,
        captureStatus_out: u64,
        id_out: u64,
        graph_out: u64,
        dependencies_out: u64,
        numDependencies_out: u64,
        own: bool,
    ) -> i32 {
        cuStreamGetCaptureInfo_v3(
            hStream,
            captureStatus_out,
            id_out,
            graph_out,
            dependencies_out,
            0,
            numDependencies_out,
            own,
        )
    }
}
