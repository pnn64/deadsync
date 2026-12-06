//! Strict, versioned noteskin pack manifest JSON schema.

use deadlib_serialize::{
    json::{Encode, Writer},
    json_decode_struct, json_field,
};

/// A versioned, self-described collection of customizable noteskins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub schema: u32,
    pub id: String,
    pub version: String,
    pub source: String,
    pub skins: Vec<Skin>,
}

/// A base noteskin with named choices and a compact preview atlas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skin {
    pub id: String,
    pub base: String,
    pub preview: String,
    pub options: Vec<Choice>,
}

/// One replacement set for one visual part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub slot: String,
    pub id: String,
    pub label: String,
    pub cell: u16,
    pub files: Vec<FileSwap>,
    pub metrics: Vec<MetricSwap>,
}

/// A base-relative filename replaced by a pack-relative source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSwap {
    pub target: String,
    pub source: String,
}

/// A metric applied before noteskin compilation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricSwap {
    pub section: String,
    pub key: String,
    pub value: String,
}

json_decode_struct!(deny_unknown impl<'a> Manifest, "Manifest", {
    schema: required => "schema",
    id: required => "id",
    version: required => "version",
    source: required => "source",
    skins: required => "skins",
});

impl Encode for Manifest {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("schema"), &self.schema);
            object.field_name(json_field!("id"), &self.id);
            object.field_name(json_field!("version"), &self.version);
            object.field_name(json_field!("source"), &self.source);
            object.field_name(json_field!("skins"), &self.skins);
        });
    }
}

json_decode_struct!(deny_unknown impl<'a> Skin, "Skin", {
    id: required => "id",
    base: required => "base",
    preview: required => "preview",
    options: required => "options",
});

impl Encode for Skin {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("id"), &self.id);
            object.field_name(json_field!("base"), &self.base);
            object.field_name(json_field!("preview"), &self.preview);
            object.field_name(json_field!("options"), &self.options);
        });
    }
}

json_decode_struct!(deny_unknown impl<'a> Choice, "Choice", {
    slot: required => "slot",
    id: required => "id",
    label: required => "label",
    cell: required => "cell",
    files: required => "files",
    metrics: default => "metrics",
});

impl Encode for Choice {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("slot"), &self.slot);
            object.field_name(json_field!("id"), &self.id);
            object.field_name(json_field!("label"), &self.label);
            object.field_name(json_field!("cell"), &self.cell);
            object.field_name(json_field!("files"), &self.files);
            object.field_name(json_field!("metrics"), &self.metrics);
        });
    }
}

json_decode_struct!(deny_unknown impl<'a> FileSwap, "FileSwap", {
    target: required => "target",
    source: required => "source",
});

impl Encode for FileSwap {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("target"), &self.target);
            object.field_name(json_field!("source"), &self.source);
        });
    }
}

json_decode_struct!(deny_unknown impl<'a> MetricSwap, "MetricSwap", {
    section: required => "section",
    key: required => "key",
    value: required => "value",
});

impl Encode for MetricSwap {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("section"), &self.section);
            object.field_name(json_field!("key"), &self.key);
            object.field_name(json_field!("value"), &self.value);
        });
    }
}
