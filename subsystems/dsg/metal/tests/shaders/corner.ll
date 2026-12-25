; Written by hand, not by a Metal compiler. In Metal's shading language it is:
;
;   struct Corner { float4 position [[position]]; float2 uv; };
;   vertex Corner corner(uint id [[vertex_id]], device const float4* corners [[buffer(0)]]) {
;       return { float4(corners[id].xy, 0, 1), corners[id].zw };
;   }
source_filename = "corner"
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx14.0.0"

%struct.Corner = type { <4 x float>, <2 x float> }

define %struct.Corner @corner(i32 %id, ptr addrspace(1) nocapture readonly %corners) {
entry:
  %index = zext i32 %id to i64
  %at = getelementptr inbounds <4 x float>, ptr addrspace(1) %corners, i64 %index
  %corner = load <4 x float>, ptr addrspace(1) %at, align 16
  %position = shufflevector <4 x float> %corner, <4 x float> <float 0.0, float 1.0, float undef, float undef>, <4 x i32> <i32 0, i32 1, i32 4, i32 5>
  %uv = shufflevector <4 x float> %corner, <4 x float> undef, <2 x i32> <i32 2, i32 3>
  %out0 = insertvalue %struct.Corner undef, <4 x float> %position, 0
  %out1 = insertvalue %struct.Corner %out0, <2 x float> %uv, 1
  ret %struct.Corner %out1
}

!air.vertex = !{!0}
!0 = !{ptr @corner, !1, !4}
!1 = !{!2, !3}
!2 = !{!"air.position", !"air.arg_type_name", !"float4", !"air.arg_name", !"position"}
!3 = !{!"air.vertex_output", !"generated(2uvDv2_f)", !"air.arg_type_name", !"float2", !"air.arg_name", !"uv"}
!4 = !{!5, !6}
!5 = !{i32 0, !"air.vertex_id", !"air.arg_type_name", !"uint", !"air.arg_name", !"id"}
!6 = !{i32 1, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 16, !"air.arg_type_align_size", i32 16, !"air.arg_type_name", !"float4", !"air.arg_name", !"corners"}

!air.version = !{!100}
!air.language_version = !{!101}
!100 = !{i32 2, i32 6, i32 0}
!101 = !{!"Metal", i32 3, i32 1, i32 0}
