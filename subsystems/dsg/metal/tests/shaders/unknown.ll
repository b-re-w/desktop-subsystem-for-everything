; Written by hand, not by a Metal compiler: a kernel that calls a function of the shading language's
; library that does not exist, as a feature of a newer Metal is to a translator that does not know it.
source_filename = "unknown"
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx14.0.0"

define void @unknown(ptr addrspace(1) %out) {
entry:
  %value = call i32 @air.feature_of_a_newer_metal.i32(i32 1)
  store i32 %value, ptr addrspace(1) %out, align 4
  ret void
}

declare i32 @air.feature_of_a_newer_metal.i32(i32)

!air.kernel = !{!0}
!0 = !{ptr @unknown, !1, !2}
!1 = !{}
!2 = !{!3}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"out"}

!air.version = !{!100}
!air.language_version = !{!101}
!100 = !{i32 2, i32 6, i32 0}
!101 = !{!"Metal", i32 3, i32 1, i32 0}
