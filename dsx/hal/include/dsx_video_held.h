// SPDX-License-Identifier: Apache-2.0
//
// How many packets of a video a decoder may hold before the first picture comes out of it. The
// guest's codec tells the framework so (its output delay): an app that is let in with fewer waits
// for a picture while the decoder waits for a packet, and the video stands still. What the host
// counts by is the same (`Codec::most_held` in dsx/hal/video.rs, whose test reads this file).

#pragma once

#include <cstdint>

namespace dsx {

// The picture buffer of H.264 has 16 frames at most, and a stream that does not say how much it
// reorders may have all of them held. Each field of an interlaced frame may be a packet.
inline constexpr uint32_t kMostHeldH264 = 32;
// The picture buffer of HEVC has 16 pictures at most, and a field is a picture of its own.
inline constexpr uint32_t kMostHeldHevc = 16;
// VP9 and AV1 show a picture as it is decoded, and reorder none. This is for what a decoder has
// under way at a time.
inline constexpr uint32_t kMostHeldVp9 = 8;
inline constexpr uint32_t kMostHeldAv1 = 8;

}  // namespace dsx
