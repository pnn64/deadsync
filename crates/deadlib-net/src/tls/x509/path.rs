//! Bounded server certificate path building for the default client policy.
use super::{Certificate, Error, PublicKey, names::Constraints};

#[derive(Clone, Copy)]
pub struct Anchor<'a> {
    subject: &'a [u8],
    spki: &'a [u8],
    constraints: Option<&'a [u8]>,
}

// The HTTP client and the independent verifier use the same snapshot.
pub static ROOTS: &[Anchor<'static>] = include!("../../http/anchors.in");

impl<'a> Anchor<'a> {
    /// Only call with a locally trusted CA, never with a peer-supplied root.
    pub fn from_der(input: &'a [u8]) -> Result<Self, Error> {
        let ca = Certificate::decode::<true>(input)?;
        Ok(Self {
            subject: ca.subject,
            spki: ca.key()?.0,
            constraints: ca.extensions.constraints,
        })
    }
}

// Custom roots can come from temporary DER buffers. Copy only the three
// fields used during verification, once, in a single allocation per CA.
// Keep the shipped roots borrowed and preserve an explicitly empty constraint.
pub(crate) struct OwnedAnchor {
    data: Box<[u8]>,
    subject_end: usize,
    key_end: usize,
    constrained: bool,
}

impl OwnedAnchor {
    pub(crate) fn from_der(der: &[u8]) -> Result<Self, Error> {
        let a = Anchor::from_der(der)?;
        let subject_end = a.subject.len();
        let key_end = subject_end + a.spki.len();
        let data = [a.subject, a.spki, a.constraints.unwrap_or_default()].concat();
        Ok(Self {
            data: data.into_boxed_slice(),
            subject_end,
            key_end,
            constrained: a.constraints.is_some(),
        })
    }

    fn view(&self) -> Anchor<'_> {
        Anchor {
            subject: &self.data[..self.subject_end],
            spki: &self.data[self.subject_end..self.key_end],
            constraints: self.constrained.then_some(&self.data[self.key_end..]),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Trust<'a> {
    pub(crate) anchors: &'a [Anchor<'a>],
    pub(crate) custom: &'a [OwnedAnchor],
}

impl<'a> Trust<'a> {
    pub(crate) fn borrowed(anchors: &'a [Anchor<'a>]) -> Self {
        Self {
            anchors,
            custom: &[],
        }
    }
}

struct Search<'a> {
    trust: Trust<'a>,
    intermediates: &'a [&'a [u8]],
    now: u64,
    signatures: usize,
    comparisons: usize,
    calls: usize,
}

// One stack node per candidate. The child links point back towards
// the end entity, so completed paths can be checked in issuance order.
struct Node<'a> {
    cert: &'a Certificate<'a>,
    child: Option<&'a Node<'a>>,
}

impl<'a> Node<'a> {
    fn descendants(&'a self) -> impl Iterator<Item = &'a Certificate<'a>> {
        std::iter::successors(Some(self), |current| current.child).map(|node| node.cert)
    }
}

impl Certificate<'_> {
    /// Authenticate a TLS server using only the supplied local anchors.
    /// The peer may send intermediates in any order. Time is Unix seconds.
    pub fn verify_server(
        &self,
        host: &str,
        now: u64,
        intermediates: &[&[u8]],
        anchors: &[Anchor<'_>],
    ) -> Result<(), Error> {
        self.verify_with(host, now, intermediates, Trust::borrowed(anchors))
    }

    pub(crate) fn verify_with(
        &self,
        host: &str,
        now: u64,
        intermediates: &[&[u8]],
        trust: Trust<'_>,
    ) -> Result<(), Error> {
        let mut search = Search {
            trust,
            intermediates,
            now,
            signatures: 100,
            comparisons: 250_000,
            calls: 200_000,
        };
        search.build(
            &Node {
                cert: self,
                child: None,
            },
            0,
            0,
        )?;
        self.check_name(host)
    }
}

impl Search<'_> {
    fn build(&mut self, path: &Node<'_>, depth: usize, position: usize) -> Result<(), Error> {
        let head = path.cert;
        head.check_role(self.now, depth, position)?;
        let mut best = Error::UnknownIssuer;
        for anchor in self
            .trust
            .anchors
            .iter()
            .copied()
            .chain(self.trust.custom.iter().map(OwnedAnchor::view))
        {
            if anchor.subject != head.issuer {
                continue;
            }
            match self.verify_path(path, &anchor) {
                Ok(()) => return Ok(()),
                Err(e) => best.record(e)?,
            }
        }
        for (i, der) in self.intermediates.iter().enumerate() {
            let ca = match Certificate::parse(der) {
                Ok(ca) => ca,
                Err(e) => {
                    best.record(e)?;
                    continue;
                }
            };
            if ca.subject != head.issuer
                || path
                    .descendants()
                    .any(|c| c.subject == ca.subject && c.spki == ca.spki)
            {
                continue;
            }
            self.calls = self.calls.checked_sub(1).ok_or(Error::Budget)?;
            if depth == 6 {
                best.record(Error::Depth)?;
                continue;
            }
            let next = Node {
                cert: &ca,
                child: Some(path),
            };
            match self.build(&next, depth + 1, i + 1) {
                Ok(()) => return Ok(()),
                Err(e) => best.record(e)?,
            }
        }
        Err(best)
    }

    fn verify_path(&mut self, path: &Node<'_>, anchor: &Anchor<'_>) -> Result<(), Error> {
        let mut issuer = PublicKey(anchor.spki);
        for cert in path.descendants() {
            self.signatures = self.signatures.checked_sub(1).ok_or(Error::Budget)?;
            cert.check_signed_by(issuer)?;
            issuer = cert.key()?;
        }
        let mut inherited = anchor.constraints;
        let mut next = Some(path);
        while let Some(node) = next {
            if let Some(data) = inherited {
                let constraints = Constraints::parse(data)?;
                for cert in node.descendants() {
                    constraints.check(cert, &mut self.comparisons)?;
                }
            }
            inherited = node.cert.extensions.constraints;
            next = node.child;
        }
        Ok(())
    }
}

impl Error {
    // Keep the most specific rejection when trying alternate paths.
    // Work limits apply across the entire search, including dead ends.
    fn record(&mut self, other: Self) -> Result<(), Self> {
        if other == Self::Budget {
            return Err(other);
        }
        if other.priority() > self.priority() {
            *self = other;
        }
        Ok(())
    }
    fn priority(&self) -> u8 {
        match self {
            Self::Expired(_) | Self::NotYetValid(_) => 14,
            Self::Name => 13,
            Self::Signature => 12,
            Self::AlgorithmMismatch => 11,
            Self::EmptyUsage => 10,
            Self::Usage(_) => 9,
            Self::Constraint => 8,
            Self::PathLength => 7,
            Self::CaAsLeaf | Self::LeafAsCa => 6,
            Self::InvalidValidity => 5,
            Self::Unsupported => 4,
            Self::Version | Self::CriticalExtension => 3,
            Self::Depth => 2,
            Self::Der | Self::DuplicateExtension => 1,
            Self::UnknownIssuer | Self::Budget => 0,
        }
    }
}

#[cfg(test)]
#[test]
fn pinned_roots() {
    use super::Reader;
    assert_eq!(ROOTS.len(), 112);
    for root in ROOTS {
        let mut key = Reader(root.spki);
        key.take(48).unwrap();
        key.bits().unwrap();
        key.end().unwrap();
        if let Some(der) = root.constraints {
            Constraints::parse(der).unwrap();
        }
    }
}
