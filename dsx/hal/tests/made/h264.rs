//! H.264 streams written bit by bit, for tests that have to know all that a stream says of itself.

/// Writes the bits of an H.264 NAL unit's payload, most significant first.
#[derive(Default)]
struct Bits {
    bits: Vec<bool>,
}

impl Bits {
    fn u(&mut self, count: u32, value: u32) {
        for shift in (0..count).rev() {
            self.bits.push((value >> shift) & 1 == 1);
        }
    }

    /// An unsigned Exp-Golomb code, ue(v).
    fn ue(&mut self, value: u32) {
        let code = value + 1;
        let len = 32 - code.leading_zeros();
        self.u(len - 1, 0);
        self.u(len, code);
    }

    /// A signed Exp-Golomb code, se(v).
    fn se(&mut self, value: i32) {
        let mapped = if value > 0 {
            2 * value as u32 - 1
        } else {
            2 * value.unsigned_abs()
        };
        self.ue(mapped);
    }

    /// The NAL unit with its start code: the header byte, then the payload with its stop bit,
    /// byte aligned, with an emulation prevention byte wherever two zero bytes would be
    /// followed by one of 0 to 3.
    fn nal(mut self, header: u8) -> Vec<u8> {
        self.bits.push(true);
        while self.bits.len() % 8 != 0 {
            self.bits.push(false);
        }
        let mut out = vec![0, 0, 0, 1, header];
        let mut zeros = 0;
        for byte in self.bits.chunks(8) {
            let byte = byte
                .iter()
                .fold(0u8, |acc, &bit| (acc << 1) | u8::from(bit));
            if zeros >= 2 && byte <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        out
    }
}

/// The size of the pictures, in macroblocks: 320x240.
const MBS: (u32, u32) = (20, 15);

/// A stream of mid grey pictures as the guest's media extractor hands it to a decoder. The first is an IDR picture that
/// predicts each macroblock from its neighbours (128 at the edges) with no residual, and each other one is a P picture
/// that skips every macroblock. All of them are references, and one is kept.
#[derive(Debug, Clone)]
pub struct Stream {
    pub profile_idc: u32,
    /// The six flags `constraint_set0_flag` to `constraint_set5_flag` and the two zeros behind them.
    pub constraints: u32,
    pub level_idc: u32,
    /// What the stream says of the order that its pictures are shown in: type 0 has a number in each picture, and with
    /// type 2 they are shown as they are decoded.
    pub pic_order_cnt_type: u32,
    /// `max_num_reorder_frames` and `max_dec_frame_buffering`, when it says so much.
    pub restriction: Option<(u32, u32)>,
    /// The number of each picture for the order it is shown in.
    pub order: Vec<u32>,
}

impl Stream {
    /// `count` pictures that are shown as they are decoded, which nothing in the stream says: Main profile at level 5.1,
    /// whose picture buffer has 16 of this size, picture order count type 0, and no VUI.
    pub fn grey(count: u32) -> Stream {
        Stream {
            profile_idc: 77,
            constraints: 0,
            level_idc: 51,
            pic_order_cnt_type: 0,
            restriction: None,
            order: (0..count).map(|n| 2 * n).collect(),
        }
    }

    /// Its SPS and its PPS, and then each picture as an access unit in Annex B.
    pub fn packets(&self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let frames = (0..).zip(&self.order).map(|(n, poc)| match n {
            0 => self.idr(),
            n => self.skipped(n, *poc),
        });
        (vec![self.sps(), pps()], frames.collect())
    }

    fn sps(&self) -> Vec<u8> {
        let mut sps = Bits::default();
        sps.u(8, self.profile_idc);
        sps.u(8, self.constraints);
        sps.u(8, self.level_idc);
        sps.ue(0); // seq_parameter_set_id
        sps.ue(0); // log2_max_frame_num_minus4: frame_num in 4 bits
        sps.ue(self.pic_order_cnt_type);
        if self.pic_order_cnt_type == 0 {
            sps.ue(4); // log2_max_pic_order_cnt_lsb_minus4: 8 bits
        }
        sps.ue(1); // max_num_ref_frames
        sps.u(1, 0); // gaps_in_frame_num_value_allowed_flag
        sps.ue(MBS.0 - 1);
        sps.ue(MBS.1 - 1);
        sps.u(1, 1); // frame_mbs_only_flag
        sps.u(1, 1); // direct_8x8_inference_flag
        sps.u(1, 0); // frame_cropping_flag
        sps.u(1, u32::from(self.restriction.is_some())); // vui_parameters_present_flag
        if let Some((reorder, buffering)) = self.restriction {
            // Neither an aspect ratio, overscan, a signal type, a place of the chroma, a timing, HRD parameters of the
            // two kinds nor a structure of the pictures.
            sps.u(8, 0);
            sps.u(1, 1); // bitstream_restriction_flag
            sps.u(1, 1); // motion_vectors_over_pic_boundaries_flag
            sps.ue(2); // max_bytes_per_pic_denom
            sps.ue(1); // max_bits_per_mb_denom
            sps.ue(16); // log2_max_mv_length_horizontal
            sps.ue(16); // log2_max_mv_length_vertical
            sps.ue(reorder);
            sps.ue(buffering);
        }
        sps.nal(0x67)
    }

    fn idr(&self) -> Vec<u8> {
        let mut idr = Bits::default();
        idr.ue(0); // first_mb_in_slice
        idr.ue(7); // slice_type: I, every slice of the picture
        idr.ue(0); // pic_parameter_set_id
        idr.u(4, 0); // frame_num
        idr.ue(0); // idr_pic_id
        if self.pic_order_cnt_type == 0 {
            idr.u(8, 0); // pic_order_cnt_lsb
        }
        idr.u(1, 0); // no_output_of_prior_pics_flag
        idr.u(1, 0); // long_term_reference_flag
        idr.se(0); // slice_qp_delta
        for _ in 0..MBS.0 * MBS.1 {
            idr.ue(3); // mb_type: I_16x16_2_0_0, DC prediction, no coded residual
            idr.ue(0); // intra_chroma_pred_mode: DC
            idr.se(0); // mb_qp_delta
            idr.u(1, 1); // coeff_token of the luma DC block: no coefficients (nC 0)
        }
        idr.nal(0x65)
    }

    fn skipped(&self, n: u32, poc: u32) -> Vec<u8> {
        let mut p = Bits::default();
        p.ue(0); // first_mb_in_slice
        p.ue(5); // slice_type: P, every slice of the picture
        p.ue(0); // pic_parameter_set_id
        p.u(4, n % 16); // frame_num
        if self.pic_order_cnt_type == 0 {
            p.u(8, poc % 256); // pic_order_cnt_lsb
        }
        p.u(1, 0); // num_ref_idx_active_override_flag
        p.u(1, 0); // ref_pic_list_modification_flag_l0
        p.u(1, 0); // adaptive_ref_pic_marking_mode_flag
        p.se(0); // slice_qp_delta
        p.ue(MBS.0 * MBS.1); // mb_skip_run: every macroblock
        p.nal(0x41)
    }
}

fn pps() -> Vec<u8> {
    let mut pps = Bits::default();
    pps.ue(0); // pic_parameter_set_id
    pps.ue(0); // seq_parameter_set_id
    pps.u(1, 0); // entropy_coding_mode_flag: CAVLC
    pps.u(1, 0); // bottom_field_pic_order_in_frame_present_flag
    pps.ue(0); // num_slice_groups_minus1
    pps.ue(0); // num_ref_idx_l0_default_active_minus1
    pps.ue(0); // num_ref_idx_l1_default_active_minus1
    pps.u(1, 0); // weighted_pred_flag
    pps.u(2, 0); // weighted_bipred_idc
    pps.se(0); // pic_init_qp_minus26
    pps.se(0); // pic_init_qs_minus26
    pps.se(0); // chroma_qp_index_offset
    pps.u(1, 0); // deblocking_filter_control_present_flag
    pps.u(1, 0); // constrained_intra_pred_flag
    pps.u(1, 0); // redundant_pic_cnt_present_flag
    pps.nal(0x68)
}
