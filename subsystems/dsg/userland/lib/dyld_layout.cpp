// SPDX-License-Identifier: Apache-2.0
// The types dyld writes into a file and a later dyld reads back. The build makes the version of
// that file from how the compiler lays them out (PrebuiltLoader_version.h).
#include "PrebuiltLoader.h"
#include "PrebuiltObjC.h"
#include "OptimizerObjC.h"

size_t sizes[] = {
    sizeof(dyld4::PrebuiltLoader),
    sizeof(dyld4::PrebuiltLoaderSet),
    sizeof(dyld4::ObjCBinaryInfo),
    sizeof(dyld4::Loader::FileValidationInfo),
    sizeof(dyld4::Loader::DylibPatch),
};
