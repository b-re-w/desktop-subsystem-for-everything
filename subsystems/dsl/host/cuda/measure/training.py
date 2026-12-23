# /// script
# requires-python = ">=3.10,<3.14"
# dependencies = ["numpy==2.2.6", "torch==2.9.1"]
#
# [[tool.uv.index]]
# name = "pytorch"
# url = "https://download.pytorch.org/whl/cu126"
# explicit = true
#
# [tool.uv.sources]
# torch = { index = "pytorch" }
# ///
"""A training run to time: the same work on every system it runs on.

    uv run --script training.py --data <folder>

It has what makes training slow on one system and not on another: many files that worker processes
read, batches copied from pinned memory, and many small kernels. The files are made in the folder
at the first run, always the same ones, and the seed, the batches and the steps are fixed, so the
loss it ends with says that two runs did the same.
"""

import argparse
import json
import pathlib

import numpy
import torch
from torch import nn

CLASSES = 10
SIDE = 64


class Pictures(torch.utils.data.Dataset):
    """Pictures of noise around a pattern for each class, one file each."""

    def __init__(self, folder: pathlib.Path, count: int):
        self.files = [folder / f"{index // 1000:03}" / f"{index:06}.npy" for index in range(count)]
        done = folder / f"made-{count}"
        if done.exists():
            return
        source = numpy.random.default_rng(1)
        patterns = source.integers(0, 256, (CLASSES, 3, SIDE, SIDE))
        for index, file in enumerate(self.files):
            file.parent.mkdir(parents=True, exist_ok=True)
            noise = source.integers(0, 256, (3, SIDE, SIDE))
            numpy.save(file, ((patterns[index % CLASSES] + 3 * noise) // 4).astype(numpy.uint8))
        done.touch()

    def __len__(self):
        return len(self.files)

    def __getitem__(self, index):
        return torch.from_numpy(numpy.load(self.files[index])), index % CLASSES


class Block(nn.Module):
    def __init__(self, before: int, after: int, stride: int):
        super().__init__()
        self.path = nn.Sequential(
            nn.Conv2d(before, after, 3, stride, 1, bias=False),
            nn.BatchNorm2d(after),
            nn.ReLU(inplace=True),
            nn.Conv2d(after, after, 3, 1, 1, bias=False),
            nn.BatchNorm2d(after),
        )
        self.short = nn.Conv2d(before, after, 1, stride, bias=False)

    def forward(self, pictures):
        return torch.relu(self.path(pictures) + self.short(pictures))


def main():
    options = argparse.ArgumentParser()
    options.add_argument("--data", type=pathlib.Path, required=True)
    options.add_argument("--pictures", type=int, default=20000)
    options.add_argument("--epochs", type=int, default=3)
    options.add_argument("--batch", type=int, default=128)
    options.add_argument("--workers", type=int, default=8)
    given = options.parse_args()

    torch.manual_seed(1)
    device = torch.device("cuda")
    batches = torch.utils.data.DataLoader(
        Pictures(given.data, given.pictures),
        given.batch,
        shuffle=True,
        num_workers=given.workers,
        pin_memory=True,
        drop_last=True,
        persistent_workers=given.workers > 0,
    )
    model = nn.Sequential(
        Block(3, 64, 1),
        Block(64, 128, 2),
        Block(128, 256, 2),
        Block(256, 512, 2),
        nn.AdaptiveAvgPool2d(1),
        nn.Flatten(),
        nn.Linear(512, CLASSES),
    ).to(device)
    steps = torch.optim.AdamW(model.parameters(), 1e-3)
    scaler = torch.amp.GradScaler("cuda")
    loss = None
    for _ in range(given.epochs):
        for batch, classes in batches:
            batch = batch.to(device, non_blocking=True).float() / 255
            classes = classes.to(device, non_blocking=True)
            steps.zero_grad(set_to_none=True)
            with torch.autocast("cuda", torch.float16):
                loss = nn.functional.cross_entropy(model(batch), classes)
            scaler.scale(loss).backward()
            scaler.step(steps)
            scaler.update()
    torch.cuda.synchronize()
    about = {
        "loss": round(loss.item(), 4),
        "torch": torch.__version__,
        "cuda": torch.version.cuda,
        "device": torch.cuda.get_device_name(),
        "peak_device_memory": torch.cuda.max_memory_allocated(),
    }
    print("training:", json.dumps(about))


if __name__ == "__main__":
    main()
