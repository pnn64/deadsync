//! Decode a peer's ClientHello only to determine the rejection diagnostic.
//! No extension can change the client's negotiated settings.
use super::*;

macro_rules! nonempty_list {
    ($list:expr, $name:literal) => {{
        let values = $list;
        if values.is_empty() {
            return Err(alert::reject(
                concat!(
                    "received corrupt message of type IllegalEmptyList(\"",
                    $name,
                    "\")"
                ),
                50,
            ));
        }
        values
    }};
}

fn nonempty(input: &mut &[u8], short: bool) -> Result<()> {
    if vector(input, short)?.is_empty() {
        return Err(protocol(hello::Error::EmptyValue));
    }
    Ok(())
}

fn missing_group() -> io::Error {
    protocol(hello::Error::KeyShare(hello::KeyShareError::MissingGroup))
}

fn names(input: &mut &[u8]) -> Result<()> {
    let mut list = nonempty_list!(vector(input, false)?, "ServerNames");
    let mut found = false;
    // An unknown name type has no known length. Ignore the rest of the list.
    while let Some((&0, mut rest)) = list.split_first() {
        nonempty(&mut rest, false)?;
        if found {
            return Err(server_error(hello::ServerError::InvalidName));
        }
        found = true;
        list = rest;
    }
    Ok(())
}

fn offer(input: &mut &[u8]) -> Result<()> {
    let mut ids = nonempty_list!(vector(input, false)?, "PskIdentities");
    while !ids.is_empty() {
        nonempty(&mut ids, false)?;
        ids = ids
            .get(4..)
            .ok_or_else(|| alert::reject(MISSING_LONG, 50))?;
    }
    let mut binders = nonempty_list!(vector(input, false)?, "PskBinders");
    while !binders.is_empty() {
        nonempty(&mut binders, true)?;
    }
    Ok(())
}

fn encrypted(input: &mut &[u8]) -> Result<()> {
    use hello::ServerError::*;
    match *input {
        [] => {
            return Err(alert::reject(
                r#"received corrupt message of type MissingData("EchClientHelloType")"#,
                50,
            ));
        }
        [1, rest @ ..] => *input = rest,
        [0, outer @ ..] => {
            *input = match outer.len() {
                0..=1 => return Err(server_error(MissingKdf)),
                2..=3 => return Err(server_error(MissingAead)),
                4 => return Err(server_error(MissingByte)),
                _ => &outer[5..],
            };
            vector(input, false)?;
            nonempty(input, false)?;
        }
        _ => {
            return Err(alert::reject(
                "received corrupt message of type InvalidContentType",
                50,
            ));
        }
    }
    Ok(())
}

fn field(kind: u16, mut data: &[u8]) -> Result<()> {
    use hello::ServerError::*;
    match kind {
        0 => names(&mut data)?,
        5 => match data {
            [] => {
                return Err(alert::reject(
                    r#"received corrupt message of type MissingData("CertificateStatusType")"#,
                    50,
                ));
            }
            [1, rest @ ..] => {
                data = rest;
                let mut ids = vector(&mut data, false)?;
                while !ids.is_empty() {
                    vector(&mut ids, false)?;
                }
                vector(&mut data, false)?;
            }
            _ => return Ok(()),
        },
        10 => {
            if !nonempty_list!(vector(&mut data, false)?, "NamedGroups")
                .len()
                .is_multiple_of(2)
            {
                return Err(missing_group());
            }
        }
        11 => {
            nonempty_list!(vector(&mut data, true)?, "ECPointFormats");
        }
        13 => signature_list(vector(&mut data, false)?)?,
        16 => {
            let mut list = nonempty_list!(vector(&mut data, false)?, "ProtocolNames");
            while !list.is_empty() {
                nonempty(&mut list, true)?;
            }
        }
        19 | 20 => {
            nonempty_list!(vector(&mut data, true)?, "CertificateTypes");
        }
        23 | 42 if !data.is_empty() => return Err(server_error(TrailingEmpty)),
        27 => {
            if !nonempty_list!(vector(&mut data, true)?, "CertificateCompressionAlgorithms")
                .len()
                .is_multiple_of(2)
            {
                return Err(alert::reject(
                    r#"received corrupt message of type MissingData("CertificateCompressionAlgorithm")"#,
                    50,
                ));
            }
        }
        41 => offer(&mut data)?,
        43 => {
            if !nonempty_list!(vector(&mut data, true)?, "ProtocolVersions")
                .len()
                .is_multiple_of(2)
            {
                return Err(protocol(hello::Error::MissingVersion));
            }
        }
        44 => nonempty(&mut data, false)?,
        45 => {
            nonempty_list!(vector(&mut data, true)?, "PskKeyExchangeModes");
        }
        47 => authorities(&mut data)?,
        51 => {
            let mut shares = vector(&mut data, false)?;
            while !shares.is_empty() {
                shares = shares.get(2..).ok_or_else(missing_group)?;
                nonempty(&mut shares, false)?;
            }
        }
        58 => data = data.get(2..).ok_or_else(|| server_error(MissingByte))?,
        0xfd00 => {
            if !nonempty_list!(vector(&mut data, true)?, "ExtensionTypes")
                .len()
                .is_multiple_of(2)
            {
                return Err(protocol(hello::Error::MissingExtensionType));
            }
        }
        0xfe0d => encrypted(&mut data)?,
        0xff01 => {
            vector(&mut data, true)?;
        }
        // Opaque tickets, transport parameters and unknown extensions.
        _ => return Ok(()),
    }
    if !data.is_empty() {
        return Err(alert::reject(
            r#"received corrupt message of type TrailingData("ClientExtensions")"#,
            50,
        ));
    }
    Ok(())
}

#[cold]
pub(super) fn check(data: &[u8]) -> Result<()> {
    let mut data = hello::server::client_fields(data).map_err(protocol)?;
    let suites = nonempty_list!(vector(&mut data, false)?, "CipherSuites");
    if !suites.len().is_multiple_of(2) {
        return Err(server_error(hello::ServerError::MissingSuite));
    }
    nonempty_list!(vector(&mut data, true)?, "Compressions");
    if data.is_empty() {
        return Ok(());
    }
    let list = vector(&mut data, false)?;
    let mut left = list.len();
    extensions(list, |kind, value| {
        field(kind, value)?;
        left -= 4 + value.len();
        if kind == 41 && left != 0 {
            return Err(alert::reject(
                "received corrupt message of type PreSharedKeyIsNotFinalExtension",
                47,
            ));
        }
        Ok(())
    })?;
    if !data.is_empty() {
        return Err(alert::reject(
            r#"received corrupt message of type TrailingData("ClientHelloPayload")"#,
            50,
        ));
    }
    Ok(())
}
