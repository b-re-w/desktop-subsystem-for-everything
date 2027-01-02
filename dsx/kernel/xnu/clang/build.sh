#!/usr/bin/env bash
# Builds the clang that describes types to XNU, with which the kernel keeps them apart in its heap
# (tools/builtins.h):
#
#   clang/build.sh <folder>     gives <folder>/bin, which build.sh takes as DSX_XNU_LLVM
#
# It is LLVM's own clang at the commit that `revision` names, with the change of minidarwin (MIT,
# pkgs/xnu/clang there): three builtins and the layout of a type that they say. That is for x86_64. Only
# clang is built. Its headers and the other programs are those of the computer's clang 20, llvm 20 and lld 20,
# which have the same version.
#
# It needs cmake, ninja and a C++ compiler, about 3 GB while it builds and 150 MB after it, and takes long:
# some 2,500 files of C++.
#
# DSX_XNU_JOBS    compilers at once, by default one for each processor
set -euo pipefail

into="$(mkdir -p "${1:?usage: clang/build.sh <folder>}" && cd "$1" && pwd)"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=../revision
. "$here/revision"
jobs="${DSX_XNU_JOBS:-$(nproc)}"
made="$clang_revision $minidarwin_revision $(sha256sum "${BASH_SOURCE[0]}" | cut -d' ' -f1)"
if [[ "$(cat "$into/made" 2>/dev/null || true)" == "$made" ]]; then
    echo "$into/bin"
    exit 0
fi
work="$into/work"
mkdir -p "$work"

# <name> <folder> [<folders of it>...]: one commit.
fetch() {
    local url="${1}_url" revision="${1}_revision" folder="$2"
    shift 2
    [[ -e "$folder/.git" ]] || {
        git init -q "$folder"
        git -C "$folder" remote add origin "${!url}"
        git -C "$folder" config core.autocrlf false
        git -C "$folder" config remote.origin.promisor true
        git -C "$folder" config remote.origin.partialclonefilter blob:none
        [[ $# == 0 ]] || git -C "$folder" sparse-checkout set --cone "$@"
    }
    git -C "$folder" fetch -q --depth 1 --filter=blob:none origin "${!revision}"
    git -C "$folder" checkout -q -f --detach "${!revision}"
    git -C "$folder" reset -q --hard
    git -C "$folder" clean -fdxq
}
fetch minidarwin "$work/minidarwin" pkgs/xnu/clang
fetch clang "$work/llvm" clang cmake llvm third-party

change="$work/minidarwin/pkgs/xnu/clang" clang="$work/llvm/clang"
# The change is for LLVM 21, where the traits of types have a file of their own. Here they are in this one.
# It looks for a header that this one has through others.
sed -i '0,/^#include "clang\/Sema\//s//#include "clang\/Sema\/Sema.h"\n&/' "$clang/lib/Sema/SemaExprCXX.cpp"
ln -s SemaExprCXX.cpp "$clang/lib/Sema/SemaTypeTraits.cpp"
(cd "$clang" && python3 -I "$change/patch.py")
rm "$clang/lib/Sema/SemaTypeTraits.cpp"
# LLVM 21 has a function there that names a builtin of a compiler, and the change calls it. What stands here
# names __alignof__ itself, in the same way.
python3 -I - "$clang/lib/AST/ItaniumMangle.cpp" <<'PY'
import sys

file = sys.argv[1]
with open(file) as source:
    text = source.read()
before = "    switch(SAE->getKind()) {\n    case UETT_XnuTypeSignature:"
if text.count(before) != 1 or "auto MangleExtensionBuiltin" in text:
    sys.exit("ItaniumMangle.cpp is not as it is known here")
with open(file, "w") as source:
    source.write(text.replace(before, """\
    auto MangleExtensionBuiltin = [&](const UnaryExprOrTypeTraitExpr *E,
                                      StringRef Name) {
      Out << 'u' << Name.size() << Name;
      if (E->isArgumentType())
        mangleType(E->getArgumentType());
      else
        mangleTemplateArgExpr(E->getArgumentExpr());
      Out << 'E';
    };

""" + before))
PY
cp "$change"/XnuTypeLayout.{cpp,h} "$clang/lib/Sema/"
sed -i 's/^  SemaExprCXX\.cpp$/&\n  XnuTypeLayout.cpp/' "$clang/lib/Sema/CMakeLists.txt"
grep -q XnuTypeLayout "$clang/lib/Sema/CMakeLists.txt"

cmake -G Ninja -S "$work/llvm/llvm" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
    -DLLVM_ENABLE_PROJECTS=clang -DLLVM_TARGETS_TO_BUILD=X86 -DLLVM_ENABLE_ASSERTIONS=OFF \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF \
    -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_TERMINFO=OFF \
    -DCLANG_ENABLE_STATIC_ANALYZER=OFF -DCLANG_ENABLE_ARCMT=OFF -DCLANG_INCLUDE_TESTS=OFF \
    -DLLVM_PARALLEL_LINK_JOBS=1 > "$into/cmake.log"
ninja -C "$work/build" -j"$jobs" clang > "$into/ninja.log" || { tail -40 "$into/ninja.log" >&2; exit 1; }

rm -rf "$into/bin" "$into/lib"
mkdir -p "$into/bin" "$into/lib" "$into/licences"
install -s "$(readlink -f "$work/build/bin/clang")" "$into/bin/clang"
ln -s clang "$into/bin/clang++"
theirs="$(dirname "$(clang-20 -print-prog-name=clang)")"
for program in "$theirs"/*; do
    [[ -e "$into/bin/$(basename "$program")" ]] || ln -s "$program" "$into/bin/"
done
ln -s "$(dirname "$(clang-20 -print-resource-dir)")" "$into/lib/clang"
cp "$work/llvm/clang/LICENSE.TXT" "$into/licences/clang.txt"
cp "$work/minidarwin/LICENSE" "$into/licences/minidarwin.txt"

# The change's own tests, which are true or do not compile.
for language in c cpp; do
    "$into/bin/clang" --target=x86_64-apple-macos -ffreestanding -nostdinc -O2 \
        $([[ $language == c ]] || echo -std=c++20) -c "$change/layout-test.$language" -o /dev/null
done
echo "$made" > "$into/made"
# Nothing of this is needed any more.
rm -rf "$work"
echo "$into/bin"
