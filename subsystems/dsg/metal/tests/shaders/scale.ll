; Written by hand, not by a Metal compiler. In Metal's shading language it is:
;
;   kernel void scale(device const uint* in [[buffer(0)]], device uint* out [[buffer(1)]],
;                     constant uint& factor [[buffer(2)]], uint id [[thread_position_in_grid]]) {
;       out[id] = in[id] * factor + id;
;   }
source_filename = "scale"
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx14.0.0"

define void @scale(ptr addrspace(1) nocapture readonly %in, ptr addrspace(1) nocapture writeonly %out, ptr addrspace(2) nocapture readonly dereferenceable(4) %factor, i32 %id) {
entry:
  %index = zext i32 %id to i64
  %from = getelementptr inbounds i32, ptr addrspace(1) %in, i64 %index
  %value = load i32, ptr addrspace(1) %from, align 4
  %by = load i32, ptr addrspace(2) %factor, align 4
  %scaled = mul i32 %value, %by
  %result = add i32 %scaled, %id
  %to = getelementptr inbounds i32, ptr addrspace(1) %out, i64 %index
  store i32 %result, ptr addrspace(1) %to, align 4
  ret void
}

!air.kernel = !{!0}
!0 = !{ptr @scale, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5, !6}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"in"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.buffer", !"air.buffer_size", i32 4, !"air.location_index", i32 2, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"factor"}
!6 = !{i32 3, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"id"}

!air.version = !{!100}
!air.language_version = !{!101}
!100 = !{i32 2, i32 6, i32 0}
!101 = !{!"Metal", i32 3, i32 1, i32 0}
