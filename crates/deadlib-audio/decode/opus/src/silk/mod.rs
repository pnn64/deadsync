//! SILK speech decoding and packet-loss concealment.

pub(crate) mod cng;
pub(crate) mod dec_api;
pub(crate) mod decode_core;
pub(crate) mod decode_frame;
pub(crate) mod decode_indices;
pub(crate) mod decode_parameters;
pub(crate) mod decode_pulses;
pub(crate) mod decoder_structs;
pub(crate) mod define;
pub(crate) mod gain_quant;
pub(crate) mod init_decoder;
pub(crate) mod lpc_analysis;
pub(crate) mod lpc_fit;
pub(crate) mod macros;
pub(crate) mod nlsf;
pub(crate) mod nlsf_decode;
pub(crate) mod nlsf_unpack;
pub(crate) mod plc;
pub(crate) mod resampler;
pub(crate) mod shell_coder;
pub(crate) mod sigproc_fix;
pub(crate) mod stereo;
pub(crate) mod structs;
pub(crate) mod tables;
pub(crate) mod tables_nlsf;
