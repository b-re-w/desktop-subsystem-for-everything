"""Whether PyTorch trains with several processes by NCCL (torchrun, DistributedDataParallel).

    NCCL_MULTI_RANK_GPU_ENABLE=1 torchrun --standalone --nproc-per-node 2 check_nccl_torch.py

Each process has the GPU of its number, or shares the one there is. The gradients of the group are compared
with those of one process that has the whole batch. Each check is a line that begins with `ok` or `WRONG`.
"""

import os
import sys

import torch
import torch.distributed as together
from torch import nn
from torch.nn.parallel import DistributedDataParallel

rank, ranks = int(os.environ["RANK"]), int(os.environ["WORLD_SIZE"])
device = torch.device("cuda", rank % torch.cuda.device_count())
torch.cuda.set_device(device)
wrong = 0


def line(good, what):
    """Said once, and right only when every process says so."""
    global wrong
    votes = torch.tensor([int(good)], device=device)
    together.all_reduce(votes, op=together.ReduceOp.MIN)
    if rank == 0:
        wrong += not votes.item()
        print("ok   " if votes.item() else "WRONG", what, flush=True)


def model():
    torch.manual_seed(1)
    layers = nn.Conv2d(3, 16, 3), nn.ReLU(), nn.Flatten(), nn.Linear(16 * 30 * 30, 10)
    return nn.Sequential(*layers).to(device)


together.init_process_group("nccl", device_id=device)
given = torch.full((1000,), float(rank + 1), device=device)
together.all_reduce(given)
line(bool((given == ranks * (ranks + 1) / 2).all()), "the sum of what every process has")
got = [torch.empty(1000, device=device) for _ in range(ranks)]
together.all_gather(got, torch.full((1000,), float(rank), device=device))
line(all(bool((one == at).all()) for at, one in enumerate(got)), "every process has what each gave")
together.barrier()

torch.manual_seed(2)
images = torch.randn(8 * ranks, 3, 32, 32).to(device)
labels = torch.randint(10, (8 * ranks,)).to(device)
alone, shared = model(), DistributedDataParallel(model(), device_ids=[device.index])
ours = slice(rank * 8, (rank + 1) * 8)
steps = [torch.optim.SGD(one.parameters(), lr=0.1) for one in (alone, shared)]
apart = 0.0
for _ in range(5):
    for one, step, part in (alone, steps[0], slice(None)), (shared, steps[1], ours):
        step.zero_grad()
        nn.functional.cross_entropy(one(images[part]), labels[part]).backward()
        step.step()
    for one, other in zip(alone.parameters(), shared.module.parameters()):
        apart = max(apart, float((one - other).abs().max() / one.abs().max()))
line(apart < 1e-3, f"five steps of a training are those of one process (off by {apart:.1e} at most)")
together.destroy_process_group()
sys.exit(1 if wrong else 0)
