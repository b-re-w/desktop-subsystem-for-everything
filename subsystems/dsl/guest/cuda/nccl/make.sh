#!/usr/bin/env bash
# Builds NCCL into /made, in the container that build.sh starts:
#
#   make.sh <x86_64|aarch64> <jobs> <user>:<group>
set -euo pipefail
machine="$1" jobs="$2" owner="$3"

# The tag v2.32.7-1, by its commit.
version=2.32.7-1
commit=351f33fd087e0c4d0cfb99f1c61dc13da7996c28
source_sum=0bdfc64116350a20907cbe856912c66b95b1bad647c2f7e25d83fc80a33bf2f9
# The CUDA Toolkit 12.9.1, of which the compiler, the headers and the runtime to link with are taken. The sums
# are those of NVIDIA's list, redistrib_12.9.1.json.
toolkit=https://developer.download.nvidia.com/compute/cuda/redist
case "$machine" in
    x86_64)
        platform=linux-x86_64
        parts="cuda_nvcc 12.9.86 7a1a5b652e5ef85c82b721d10672fc9a2dbaab44e9bd3c65a69517bf53998c35
cuda_cudart 12.9.79 1f6ad42d4f530b24bfa35894ccf6b7209d2354f59101fd62ec4a6192a184ce99
cuda_cccl 12.9.27 8b1a5095669e94f2f9afd7715533314d418179e9452be61e2fde4c82a3e542aa
cuda_nvml_dev 12.9.79 1ad0866dbfff6a9e2661f5348e4ca4c2a4e40882b90014ab127f2734856ecccb
cuda_nvtx 12.9.79 819bc39192955e6ba2067de39b85f30e157de462945e54b12bfdeda429d793fb"
        ;;
    aarch64)
        platform=linux-sbsa
        parts="cuda_nvcc 12.9.86 0aa1fce92dbae76c059c27eefb9d0ffb58e1291151e44ff7c7f1fc2dd9376c0d
cuda_cudart 12.9.79 8b422a3b2cb8452cb678181b0bf9d7aa7342df168b5319c5488ae3b8514101fc
cuda_cccl 12.9.27 8c3da24801b500f1d9217d191bb4b63e5d2096c8e7d0b7695e876853180ba82f
cuda_nvml_dev 12.9.79 e97e668ead7ebc1fb7e93ffe303019660d0119c4e4d0e8ef26ce012bbbea9b34
cuda_nvtx 12.9.79 dae359c2c51f83a5cd402468f481a82aeb6d32d79dc707d3625607e83cf97ceb"
        ;;
esac

export DEBIAN_FRONTEND=noninteractive
apt-get -qq update
apt-get -qq install -y ca-certificates curl g++ make python3 xz-utils > /dev/null
cd /work

# fetched <url> <sum> <file>: a file whose bytes are those its maker says, or nothing.
fetched() {
    curl -fsSL --retry 3 -o "$3" "$1"
    echo "$2  $3" | sha256sum -c --quiet
}
mkdir cuda nccl
while read -r part release sum; do
    fetched "$toolkit/$part/$platform/$part-$platform-$release-archive.tar.xz" "$sum" part.tar.xz
    tar xJf part.tar.xz -C cuda --strip-components=1
    rm part.tar.xz
done <<< "$parts"
fetched "https://codeload.github.com/NVIDIA/nccl/tar.gz/$commit" "$source_sum" nccl.tar.gz
tar xzf nccl.tar.gz -C nccl --strip-components=1
rm nccl.tar.gz

# Code for each kind of GPU that a driver of today works for, and for any other what its driver compiles.
kinds=
for kind in 75 80 90 100 120; do kinds="$kinds -gencode=arch=compute_$kind,code=sm_$kind"; done
kinds="$kinds -gencode=arch=compute_61,code=compute_61"
make -C nccl/src lib -j "$jobs" BUILDDIR=/work/built CUDA_HOME=/work/cuda CUDA_LIB=/work/cuda/lib \
    CUDARTLIB=cudart NVCC_GENCODE="$kinds" > /made/nccl-build.log 2>&1 ||
    { tail -n 60 /made/nccl-build.log; exit 1; }
rm /made/nccl-build.log

library=/made/libnccl.so.2
install -m 755 built/lib/libnccl.so.2 "$library"
strip --strip-unneeded "$library"

# It has the runtime as a library, by the name this subsystem has it by, and no other inside it.
grep -q 'NEEDED *libcudart.so.12$' <<< "$(objdump -p "$library")" || { echo "it does not ask for libcudart.so.12" >&2; exit 1; }
if grep -q 'cudaGetExportTable\|cuGetExportTable' "$library"; then
    echo "there is a CUDA runtime inside it" >&2
    exit 1
fi
# This subsystem's runtime has every function that it calls.
nm -D --undefined-only "$library" | awk '{ print $2 }' | sed 's/@.*//' | grep -E '^(__)?cuda' | sort -u > /made/nccl-asked.txt
awk '/^(bent|guest|call) / { print $2 }
     /^# (cudaLaunchKernel|__cuda)/ { for (at = 2; at <= NF; at++) print $at }' /calls/runtime.calls | sort -u > had
comm -23 /made/nccl-asked.txt had > missing
newest="$(objdump -T "$library" | grep -oE 'GLIBC_2\.[0-9]+' | sed 's/GLIBC_//' | sort -uV | tail -n 1)"
[ "$(printf '%s\n' "$newest" 2.35 | sort -V | tail -n 1)" = 2.35 ] || { echo "it needs glibc $newest" >&2; exit 1; }

install -m 644 nccl/LICENSE.txt /made/nccl-license.txt
install -m 644 nccl/ThirdPartyNotices.txt /made/nccl-third-party.txt
echo "NCCL $version ($commit), built with CUDA 12.9.1 and CUDARTLIB=cudart, glibc $newest" > /made/nccl-version.txt
if [ -s missing ]; then
    install -m 644 missing /made/nccl-missing.txt
    echo "this subsystem's runtime lacks what NCCL calls: $(tr '\n' ' ' < missing)" >&2
fi
chown -R "$owner" /made
[ ! -s missing ] || exit 3
