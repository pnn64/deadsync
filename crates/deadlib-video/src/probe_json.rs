//! Borrowed FFprobe JSON metadata schema.

use deadlib_serialize::json_decode_struct;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ProbeOutput<'a> {
    pub(super) streams: Vec<ProbeStream<'a>>,
    pub(super) format: Option<ProbeFormat<'a>>,
}

json_decode_struct!(impl<'a> ProbeOutput<'a>, "ProbeOutput", {
    streams: required => "streams",
    format: optional => "format",
});

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ProbeStream<'a> {
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) avg_frame_rate: Option<&'a str>,
    pub(super) r_frame_rate: Option<&'a str>,
    pub(super) duration: Option<&'a str>,
    pub(super) color_space: Option<&'a str>,
    pub(super) color_range: Option<&'a str>,
}

json_decode_struct!(impl<'a> ProbeStream<'a>, "ProbeStream", {
    width: optional => "width",
    height: optional => "height",
    avg_frame_rate: optional => "avg_frame_rate",
    r_frame_rate: optional => "r_frame_rate",
    duration: optional => "duration",
    color_space: optional => "color_space",
    color_range: optional => "color_range",
});

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ProbeFormat<'a> {
    pub(super) duration: Option<&'a str>,
}

json_decode_struct!(impl<'a> ProbeFormat<'a>, "ProbeFormat", {
    duration: optional => "duration",
});
