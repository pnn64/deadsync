use deadlib_serialize::{json, json_decode_struct};

/// One pack in the ranking.
#[derive(Clone, Debug, PartialEq)]
pub struct PopularPack {
    pub name: String,
    /// arrowcloud's own score. Ordering by this rather than by arrival order
    /// is what makes the ranking independent of how the walk went.
    pub popularity: f64,
    pub simfile_count: u32,
    /// The smallest banner the service offers, which is the one worth
    /// fetching for artwork nothing draws above 104px.
    pub banner_url: Option<String>,
}

pub(crate) struct Response {
    pub(crate) data: Vec<Entry>,
    pub(crate) meta: Meta,
}

json_decode_struct!(impl<'de> Response, "Response", {
    data: default => "data",
    meta: default => "meta",
});

#[derive(Default)]
pub(crate) struct Meta {
    pub(crate) has_next_page: bool,
}

json_decode_struct!(impl<'de> Meta, "Meta", {
    has_next_page: default => "hasNextPage",
});

pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) popularity: f64,
    pub(crate) simfile_count: u32,
    pub(crate) banner_url: Option<String>,
    pub(crate) md_banner_url: Option<String>,
    pub(crate) sm_banner_url: Option<String>,
}

json_decode_struct!(impl<'de> Entry, "Entry", {
    name: required => "name",
    popularity: default => "popularity",
    simfile_count: default => "simfileCount",
    banner_url: default => "bannerUrl",
    md_banner_url: default => "mdBannerUrl",
    sm_banner_url: default => "smBannerUrl",
});

impl Entry {
    /// The pack and the smallest banner it actually serves.
    ///
    /// Only the flat fields. `bannerVariants` advertises much smaller JPEGs
    /// but points them at an older upload folder that answers 403, so reading
    /// it produced cards that spun forever -- see the note at the top of this
    /// file. When the small and medium fields are null, as they are for most
    /// entries, the full-size PNG is the one that exists.
    pub(crate) fn into_pack(self) -> PopularPack {
        PopularPack {
            name: self.name,
            popularity: self.popularity,
            simfile_count: self.simfile_count,
            banner_url: self
                .sm_banner_url
                .or(self.md_banner_url)
                .or(self.banner_url),
        }
    }
}

pub(crate) fn parse_response(body: &str) -> Result<Response, String> {
    json::decode_str(body).map_err(|error| format!("ranking: {error}"))
}
