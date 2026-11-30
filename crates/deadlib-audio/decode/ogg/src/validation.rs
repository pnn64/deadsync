use crate::{Error, Page, UNKNOWN_GRANULE_POSITION};

/// Explicit compatibility exceptions. They are disabled by default; CRC,
/// sequence, continuation, packet and physical-stream validation remain strict.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ValidationOptions {
    /// Ignore granule zero on a nonempty page that completes no packet. Some
    /// historical encoders incorrectly marked unfinished secondary headers zero.
    pub allow_zero_span_granules: bool,
    /// Permit a final EOS granule below an earlier page's granule. Only a codec
    /// chooses how to report or repair the inconsistent endpoint; this option
    /// alone neither retracts PCM nor determines its count.
    /// This never permits decreases on non-EOS pages.
    pub allow_decreasing_eos_granule: bool,
    /// Keep completed packets on pages whose position is unknown. Such pages
    /// do not provide landmarks. The codec remains responsible for timing.
    pub allow_missing_completed_granules: bool,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompatibilityStats {
    pub zero_span_granules: u64,
    pub decreasing_eos_granules: u64,
    pub missing_completed_granules: u64,
}
pub(crate) enum GranuleException {
    None,
    ZeroSpan,
    DecreasingEos,
    MissingCompleted,
}

impl CompatibilityStats {
    pub(crate) fn record(&mut self, exception: GranuleException) -> Result<(), Error> {
        let count = match exception {
            GranuleException::None => return Ok(()),
            GranuleException::ZeroSpan => &mut self.zero_span_granules,
            GranuleException::DecreasingEos => &mut self.decreasing_eos_granules,
            GranuleException::MissingCompleted => &mut self.missing_completed_granules,
        };
        *count = count
            .checked_add(1)
            .ok_or(Error::LimitExceeded("compatibility event count"))?;
        Ok(())
    }
}
pub(crate) fn granule(
    page: Page<'_>,
    header: crate::PageHeader,
    complete: usize,
    previous: u64,
    options: ValidationOptions,
) -> Result<(u64, GranuleException), Error> {
    let gp = header.granule_position;
    if complete == 0 && !page.lacing().is_empty() && gp != UNKNOWN_GRANULE_POSITION {
        if options.allow_zero_span_granules && gp == 0 {
            return Ok((previous, GranuleException::ZeroSpan));
        }
        return Err(Error::Invalid("granule on page without a completed packet"));
    }
    if gp == UNKNOWN_GRANULE_POSITION {
        if complete != 0 {
            if options.allow_missing_completed_granules {
                return Ok((previous, GranuleException::MissingCompleted));
            }
            return Err(Error::Invalid(
                "unknown granule on page with completed packets",
            ));
        }
        return Ok((previous, GranuleException::None));
    }
    if gp < previous && previous != UNKNOWN_GRANULE_POSITION {
        if !header.is_eos() || !options.allow_decreasing_eos_granule {
            return Err(Error::Invalid("decreasing granule position"));
        }
        return Ok((gp, GranuleException::DecreasingEos));
    }
    Ok((gp, GranuleException::None))
}
