#!/usr/bin/env bash
# Whether GPUs work together by NCCL in this system, in DSL or in WSL2 alike:
#
#   bash nccl.sh [torch]
#
# It fetches uv, NVIDIA's runtime and its NCCL as they are published (about 0.4 GB) into ~/dsl-cuda-check, as
# cuda-check.ps1 does, and with `torch` PyTorch as well (about 4.5 GB). In DSL the program gets this subsystem's
# NCCL in place of the one that it fetched: the first line says which file it was.
set -uo pipefail
here="$HOME/dsl-cuda-check"
own="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$here"
export UV_INSTALL_DIR="$here/bin" UV_CACHE_DIR="$here/cache" UV_PYTHON_INSTALL_DIR="$here/python" UV_NO_MODIFY_PATH=1
export PATH="$here/bin:$PATH"
[ -x "$here/bin/uv" ] || curl -LsSf https://astral.sh/uv/install.sh | sh || exit 2
uv=(uv run -q --no-project --python 3.13)
"${uv[@]}" --with nvidia-nccl-cu12==2.32.7 --with nvidia-cuda-runtime-cu12==12.9.79 python "$own/check_nccl.py"
ended=$?
if [ "${1-}" = torch ]; then
    NCCL_MULTI_RANK_GPU_ENABLE=1 timeout 600 "${uv[@]}" --with torch==2.16.0 --with numpy \
        torchrun --standalone --nproc-per-node 2 "$own/check_nccl_torch.py" || ended=1
fi
exit "$ended"
