//! Commit signature verification (RS-685).
//!
//! Android Studio marks a commit in the Git log as signed and separates a
//! trusted signature from one made by a key it has never seen. Git exposes
//! that information in three unrelated shapes, all of which this module
//! models:
//!
//! - the one-letter code of `%G?` in `git log --format`,
//! - the human text printed by `git log --show-signature`, produced by
//!   GnuPG for OpenPGP signatures or by `ssh-keygen` for SSH signatures,
//! - the machine-readable `[GNUPG:] KEYWORD ...` lines printed by
//!   `git verify-commit --raw`.
//!
//! # Formats
//!
//! ## The `%G?` code
//!
//! | Code | Meaning |
//! |---|---|
//! | `G` | good signature from a trusted key |
//! | `U` | good signature, key validity unknown |
//! | `B` | bad signature |
//! | `X` | good signature, but it has expired |
//! | `Y` | good signature, but the key has expired |
//! | `R` | good signature, but the key has been revoked |
//! | `E` | signature could not be checked (often the key is missing) |
//! | `N` | no signature |
//! | `?` | git could not determine the state |
//!
//! ## Human GnuPG output
//!
//! ```text
//! gpg: Signature made Tue 10 Dec 2026 09:14:22 AM CET
//! gpg:                using RSA key 4AEE18F83AFDEB23
//! gpg: Good signature from "Jane Doe <jane@example.com>" [ultimate]
//! ```
//!
//! The status word is `Good signature`, `BAD signature` or `Can't check
//! signature`. The bracket carries the trust of the key (`ultimate`, `full`,
//! `marginal`, `never`, `unknown`) or a validity note such as `expired` or
//! `revoked`. `WARNING:` lines are collected as warnings.
//!
//! ## Human SSH output
//!
//! ```text
//! Good "git" signature for jane@example.com with ED25519 key SHA256:Qm9va2Vk
//! ```
//!
//! ## Raw status lines
//!
//! Each line starts with `[GNUPG:]` followed by an upper-case keyword:
//!
//! ```text
//! [GNUPG:] NEWSIG
//! [GNUPG:] GOODSIG 4AEE18F83AFDEB23 Jane Doe <jane@example.com>
//! [GNUPG:] VALIDSIG 1234567890ABCDEF1234567890ABCDEF12345678 2026-12-10 1765350862 0 4 0 1 8 00
//! [GNUPG:] TRUST_ULTIMATE 0 pgp
//! ```
//!
//! Every parser is total: malformed input yields an empty or default value
//! and never panics.

use std::fmt;

/// Verification state of one commit signature.
///
/// The variants mirror git's `%G?` codes plus [`Self::MissingKey`], which
/// refines `E` when GnuPG says the public key is not available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SignatureStatus {
    /// The commit is not signed (`N`).
    Unsigned,
    /// Good signature from a trusted key (`G`).
    Good,
    /// Good signature, but the key's validity is unknown or marginal (`U`).
    GoodUntrusted,
    /// The signature does not match the commit (`B`).
    Bad,
    /// The signature itself has expired (`X`).
    ExpiredSignature,
    /// The signing key has expired (`Y`).
    ExpiredKey,
    /// The signing key has been revoked (`R`).
    RevokedKey,
    /// The signature cannot be checked because the public key is missing.
    MissingKey,
    /// The signature cannot be checked for another reason (`E`).
    Error,
    /// Git could not determine the state (`?`).
    Unknown,
}

impl SignatureStatus {
    /// Map one `%G?` code to a status.
    ///
    /// Lower-case codes are accepted. Any other character maps to
    /// [`Self::Unknown`]. `E` maps to [`Self::Error`]; the missing-key case is
    /// only known from GnuPG text or status lines.
    pub fn from_git_code(code: char) -> Self {
        match code.to_ascii_uppercase() {
            'N' => Self::Unsigned,
            'G' => Self::Good,
            'U' => Self::GoodUntrusted,
            'B' => Self::Bad,
            'X' => Self::ExpiredSignature,
            'Y' => Self::ExpiredKey,
            'R' => Self::RevokedKey,
            'E' => Self::Error,
            _ => Self::Unknown,
        }
    }

    /// The `%G?` code that best represents this status.
    ///
    /// [`Self::MissingKey`] reports `E`, as git does for a key it cannot
    /// check.
    pub fn git_code(self) -> char {
        match self {
            Self::Unsigned => 'N',
            Self::Good => 'G',
            Self::GoodUntrusted => 'U',
            Self::Bad => 'B',
            Self::ExpiredSignature => 'X',
            Self::ExpiredKey => 'Y',
            Self::RevokedKey => 'R',
            Self::MissingKey | Self::Error => 'E',
            Self::Unknown => '?',
        }
    }

    /// Whether the commit carries any signature at all.
    pub fn is_signed(self) -> bool {
        self != Self::Unsigned
    }

    /// Whether the cryptographic signature checked out.
    ///
    /// True for the whole `Good` family, including signatures that are only
    /// untrusted or whose key or signature has expired or been revoked. False
    /// for [`Self::Bad`], [`Self::MissingKey`], [`Self::Error`],
    /// [`Self::Unknown`] and [`Self::Unsigned`].
    pub fn is_verified(self) -> bool {
        matches!(
            self,
            Self::Good
                | Self::GoodUntrusted
                | Self::ExpiredSignature
                | Self::ExpiredKey
                | Self::RevokedKey
        )
    }

    /// Whether the signature is good *and* the key is trusted.
    pub fn is_trusted(self) -> bool {
        self == Self::Good
    }

    /// Short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unsigned => "no signature",
            Self::Good => "good signature",
            Self::GoodUntrusted => "good signature, untrusted key",
            Self::Bad => "bad signature",
            Self::ExpiredSignature => "expired signature",
            Self::ExpiredKey => "good signature, expired key",
            Self::RevokedKey => "good signature, revoked key",
            Self::MissingKey => "cannot check, public key missing",
            Self::Error => "cannot check signature",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for SignatureStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// How far GnuPG trusts the key that made a signature.
///
/// Ordered from least to most trusted. SSH signatures carry no trust level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TrustLevel {
    /// Trust was never assigned (`TRUST_UNDEFINED`, `[unknown]`).
    Undefined,
    /// The user marked the key as untrusted (`TRUST_NEVER`, `[never]`).
    Never,
    /// The key is marginally trusted (`TRUST_MARGINAL`, `[marginal]`).
    Marginal,
    /// The key is fully trusted (`TRUST_FULLY`, `[full]`).
    Fully,
    /// The key is ultimately trusted (`TRUST_ULTIMATE`, `[ultimate]`).
    Ultimate,
}

impl TrustLevel {
    /// Parse a GnuPG trust word such as `TRUST_FULLY`, `fully`, `full` or
    /// `ultimate`.
    ///
    /// The optional `TRUST_` prefix and the case are ignored. `unknown` is an
    /// alias for [`Self::Undefined`]. Validity notes such as `expired` or
    /// `revoked` are not trust levels and return `None`.
    pub fn from_gpg_word(word: &str) -> Option<Self> {
        let upper = word.trim().to_ascii_uppercase();
        let rest = upper.strip_prefix("TRUST_").unwrap_or(&upper);
        match rest {
            "UNDEFINED" | "UNKNOWN" => Some(Self::Undefined),
            "NEVER" => Some(Self::Never),
            "MARGINAL" => Some(Self::Marginal),
            "FULLY" | "FULL" => Some(Self::Fully),
            "ULTIMATE" => Some(Self::Ultimate),
            _ => None,
        }
    }

    /// Parse the bracket annotation of a `Good signature from` line, for
    /// example `[ultimate]` or `[full]`.
    pub fn from_bracket(text: &str) -> Option<Self> {
        let inner = text.trim().trim_start_matches('[').trim_end_matches(']');
        Self::from_gpg_word(inner)
    }

    /// Lower-case name used by git's `%GT` and by the status keywords.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Never => "never",
            Self::Marginal => "marginal",
            Self::Fully => "fully",
            Self::Ultimate => "ultimate",
        }
    }
}

impl fmt::Display for TrustLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The key that made a signature, as far as it is known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyInfo {
    /// Key algorithm, for example `RSA` or `ED25519`.
    pub algorithm: Option<String>,
    /// Long key id, for example `4AEE18F83AFDEB23`.
    pub key_id: Option<String>,
    /// Full fingerprint, when GnuPG reported one.
    pub fingerprint: Option<String>,
}

impl KeyInfo {
    /// Whether nothing is known about the key.
    pub fn is_empty(&self) -> bool {
        self.algorithm.is_none() && self.key_id.is_none() && self.fingerprint.is_none()
    }

    /// The last 16 characters of the fingerprint, else the key id.
    ///
    /// Whitespace is removed first, so a spaced fingerprint such as
    /// `1234 5678 90AB CDEF` still yields a compact id. Works on any Unicode
    /// input.
    pub fn short_id(&self) -> Option<String> {
        let source = self.fingerprint.as_deref().or(self.key_id.as_deref())?;
        let compact: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
        if compact.is_empty() {
            return None;
        }
        let chars: Vec<char> = compact.chars().collect();
        let start = chars.len().saturating_sub(16);
        Some(chars[start..].iter().collect())
    }
}

/// Everything known about one commit's signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSignature {
    /// Overall verification state.
    pub status: SignatureStatus,
    /// Signer identity as printed by GnuPG or ssh-keygen.
    pub signer: Option<String>,
    /// Key that made the signature.
    pub key: KeyInfo,
    /// Trust of the signing key, when reported.
    pub trust: Option<TrustLevel>,
    /// Raw text after `gpg: Signature made`, kept as printed.
    pub made: Option<String>,
}

impl CommitSignature {
    /// A signature with `status` and nothing else known.
    pub fn new(status: SignatureStatus) -> Self {
        Self {
            status,
            signer: None,
            key: KeyInfo::default(),
            trust: None,
            made: None,
        }
    }

    /// The unsigned default.
    pub fn unsigned() -> Self {
        Self::new(SignatureStatus::Unsigned)
    }

    /// Whether the commit carries any signature.
    pub fn is_signed(&self) -> bool {
        self.status.is_signed()
    }
}

impl Default for CommitSignature {
    fn default() -> Self {
        Self::unsigned()
    }
}

/// One `[GNUPG:]` status line.
///
/// Variants keep the fields that matter to a signature view; unknown
/// keywords are preserved in [`Self::Other`] so nothing is silently lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpgStatus {
    /// `NEWSIG` - a new signature starts.
    NewSig,
    /// `GOODSIG <key-id> <signer>`.
    GoodSig {
        /// Key id as printed.
        key_id: String,
        /// Signer identity.
        signer: String,
    },
    /// `BADSIG <key-id> <signer>`.
    BadSig {
        /// Key id as printed.
        key_id: String,
        /// Signer identity.
        signer: String,
    },
    /// `ERRSIG <key-id> <pka> <hash> <class> <time> <rc> [fingerprint]`.
    ErrSig {
        /// Key id as printed.
        key_id: String,
        /// Public-key algorithm number.
        pka: Option<String>,
        /// Hash algorithm number.
        hash: Option<String>,
        /// Signature class.
        class: Option<String>,
        /// Signature timestamp, seconds since the Unix epoch.
        timestamp: Option<u64>,
        /// GnuPG return code.
        retcode: Option<u32>,
    },
    /// `NO_PUBKEY <key-id>` - the public key is not available.
    NoPubKey {
        /// Key id as printed.
        key_id: String,
    },
    /// `EXPKEYSIG <key-id> <signer>` - the key has expired.
    ExpKeySig {
        /// Key id as printed.
        key_id: String,
        /// Signer identity.
        signer: String,
    },
    /// `REVKEYSIG <key-id> <signer>` - the key was revoked.
    RevKeySig {
        /// Key id as printed.
        key_id: String,
        /// Signer identity.
        signer: String,
    },
    /// `EXPSIG <key-id> <signer>` - the signature has expired.
    ExpSig {
        /// Key id as printed.
        key_id: String,
        /// Signer identity.
        signer: String,
    },
    /// `VALIDSIG <fingerprint> <date> <timestamp> ...`.
    ValidSig {
        /// Full fingerprint.
        fingerprint: String,
        /// Signature timestamp, seconds since the Unix epoch.
        timestamp: Option<u64>,
    },
    /// `TRUST_*` - the key's trust level.
    Trust(TrustLevel),
    /// `SIG_ID <id>`.
    SigId(String),
    /// `KEY_CONSIDERED <key-id> <flags>`.
    KeyConsidered {
        /// Key id as printed.
        key_id: String,
        /// Remaining flags.
        reason: String,
    },
    /// `POLICY_URL <url>`.
    PolicyUrl(String),
    /// Any other keyword, kept verbatim.
    Other {
        /// Upper-case keyword.
        keyword: String,
        /// Everything after the keyword.
        rest: String,
    },
}

/// Parse one `[GNUPG:]` status line.
///
/// An optional leading `gpg: ` is accepted because GnuPG writes these lines
/// to stderr when `--status-fd 2` is used. Returns `None` for anything that is
/// not a status line. Missing fields become empty strings or `None`; the
/// function never panics.
pub fn parse_gpg_status_line(line: &str) -> Option<GpgStatus> {
    let body = gpg_status_body(line)?;
    let mut parts = body.split_whitespace();
    let keyword = parts.next()?.to_ascii_uppercase();
    let rest: Vec<&str> = parts.collect();

    let first = || rest.first().copied().unwrap_or_default().to_string();
    let tail = |from: usize| rest.iter().skip(from).copied().collect::<Vec<_>>().join(" ");

    let status = match keyword.as_str() {
        "NEWSIG" => GpgStatus::NewSig,
        "GOODSIG" => GpgStatus::GoodSig {
            key_id: first(),
            signer: tail(1),
        },
        "BADSIG" => GpgStatus::BadSig {
            key_id: first(),
            signer: tail(1),
        },
        "ERRSIG" => GpgStatus::ErrSig {
            key_id: first(),
            pka: rest.get(1).map(|value| (*value).to_string()),
            hash: rest.get(2).map(|value| (*value).to_string()),
            class: rest.get(3).map(|value| (*value).to_string()),
            timestamp: rest.get(4).and_then(|value| value.parse().ok()),
            retcode: rest.get(5).and_then(|value| value.parse().ok()),
        },
        "NO_PUBKEY" => GpgStatus::NoPubKey { key_id: first() },
        "EXPKEYSIG" => GpgStatus::ExpKeySig {
            key_id: first(),
            signer: tail(1),
        },
        "REVKEYSIG" => GpgStatus::RevKeySig {
            key_id: first(),
            signer: tail(1),
        },
        "EXPSIG" => GpgStatus::ExpSig {
            key_id: first(),
            signer: tail(1),
        },
        "VALIDSIG" => GpgStatus::ValidSig {
            fingerprint: first(),
            timestamp: rest.get(2).and_then(|value| value.parse().ok()),
        },
        "SIG_ID" => GpgStatus::SigId(tail(0)),
        "KEY_CONSIDERED" => GpgStatus::KeyConsidered {
            key_id: first(),
            reason: tail(1),
        },
        "POLICY_URL" => GpgStatus::PolicyUrl(tail(0)),
        _ if keyword.starts_with("TRUST_") => match TrustLevel::from_gpg_word(&keyword) {
            Some(level) => GpgStatus::Trust(level),
            None => GpgStatus::Other {
                keyword,
                rest: tail(0),
            },
        },
        _ => GpgStatus::Other {
            keyword,
            rest: tail(0),
        },
    };
    Some(status)
}

/// Parse every `[GNUPG:]` status line in `text`, ignoring other lines.
pub fn parse_gpg_status(text: &str) -> Vec<GpgStatus> {
    text.lines().filter_map(parse_gpg_status_line).collect()
}

/// A parsed verification result ready for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureReport {
    /// The signature state.
    pub signature: CommitSignature,
    /// GnuPG warnings such as an uncertified key, in input order.
    pub warnings: Vec<String>,
    /// Raw status lines that were understood.
    pub status_lines: Vec<GpgStatus>,
}

impl SignatureReport {
    /// Whether the commit carries any signature.
    pub fn is_signed(&self) -> bool {
        self.signature.is_signed()
    }

    /// One-line description, for example `trusted signature from Jane`.
    ///
    /// The text is deterministic and meant for a status bar or a log row.
    pub fn summary(&self) -> String {
        let signature = &self.signature;
        let who = signature.signer.as_deref().unwrap_or("unknown signer");
        match signature.status {
            SignatureStatus::Unsigned => "no signature".to_string(),
            SignatureStatus::Good => format!("trusted signature from {who}"),
            SignatureStatus::GoodUntrusted => {
                format!("signature from {who} (untrusted key)")
            }
            SignatureStatus::Bad => format!("bad signature from {who}"),
            SignatureStatus::ExpiredSignature => format!("expired signature from {who}"),
            SignatureStatus::ExpiredKey => format!("signature from {who} (key expired)"),
            SignatureStatus::RevokedKey => format!("signature from {who} (key revoked)"),
            SignatureStatus::MissingKey => match signature.key.short_id() {
                Some(id) => format!("signature from {who} (public key {id} missing)"),
                None => format!("signature from {who} (public key missing)"),
            },
            SignatureStatus::Error => format!("could not verify signature from {who}"),
            SignatureStatus::Unknown => format!("unknown signature state for {who}"),
        }
    }
}

impl Default for SignatureReport {
    fn default() -> Self {
        Self {
            signature: CommitSignature::unsigned(),
            warnings: Vec::new(),
            status_lines: Vec::new(),
        }
    }
}

/// One commit of a `git log --show-signature` listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedCommit {
    /// Commit hash as printed (possibly abbreviated).
    pub hash: String,
    /// Signature parsed from the lines that followed the `commit` header.
    pub report: SignatureReport,
}

/// Parse the signature part of `git log --show-signature` output.
///
/// Every `commit <hash>` line starts a record; hash decorations such as
/// `(HEAD -> main)` are ignored. The lines up to the next `commit` header are
/// fed to [`parse_verify_output`]. Text before the first header is ignored.
/// CRLF input and a leading byte-order mark are accepted.
pub fn parse_log_show_signature(text: &str) -> Vec<SignedCommit> {
    let mut commits: Vec<(String, Vec<String>)> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = if index == 0 {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };
        if let Some(rest) = line.strip_prefix("commit ") {
            let hash = rest.split_whitespace().next().unwrap_or_default();
            if hash.is_empty() {
                continue;
            }
            commits.push((hash.to_string(), Vec::new()));
            continue;
        }
        if let Some((_, lines)) = commits.last_mut() {
            lines.push(line.to_string());
        }
    }
    commits
        .into_iter()
        .map(|(hash, lines)| SignedCommit {
            hash,
            report: parse_verify_output(&lines.join("\n")),
        })
        .collect()
}

/// Parse one tab-separated `%G?`, `%GS`, `%GK`, `%GF`, `%GT` row.
///
/// The expected git format is:
///
/// ```text
/// %G?<TAB>%GS<TAB>%GK<TAB>%GF<TAB>%GT
/// ```
///
/// Trailing fields may be omitted. Returns `None` when the first field is not
/// exactly one character, so an empty line is rejected rather than read as
/// unsigned.
pub fn parse_format_fields(line: &str) -> Option<CommitSignature> {
    let line = line.trim_end_matches(|ch| ch == '\r' || ch == '\n');
    let fields: Vec<&str> = line.split('\t').collect();
    let code = fields.first()?.trim();
    let mut chars = code.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let mut signature = CommitSignature::new(SignatureStatus::from_git_code(first));
    if let Some(field) = fields.get(1) {
        signature.signer = non_empty(field);
    }
    if let Some(field) = fields.get(2) {
        signature.key.key_id = non_empty(field);
    }
    if let Some(field) = fields.get(3) {
        signature.key.fingerprint = non_empty(field);
    }
    if let Some(field) = fields.get(4) {
        signature.trust = TrustLevel::from_gpg_word(field);
    }
    Some(signature)
}

/// Parse one commit's verification output.
///
/// Accepts a mixture of human GnuPG text, SSH signature lines and
/// `[GNUPG:]` status lines; unknown lines are ignored. When nothing signature
/// related is present the result is [`SignatureStatus::Unsigned`]. A good
/// signature is reported as [`SignatureStatus::GoodUntrusted`] when the key
/// trust is marginal, never or undefined, matching git's `U` code. Never
/// panics.
pub fn parse_verify_output(text: &str) -> SignatureReport {
    let mut signature = CommitSignature::new(SignatureStatus::Unknown);
    let mut warnings: Vec<String> = Vec::new();
    let mut status_lines: Vec<GpgStatus> = Vec::new();
    let mut saw_signature = false;

    for line in text.lines() {
        if let Some(status) = parse_gpg_status_line(line) {
            apply_gpg_status(&mut signature, &status, &mut saw_signature);
            status_lines.push(status);
            continue;
        }
        if parse_human_line(line, &mut signature, &mut warnings, &mut saw_signature) {
            continue;
        }
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if (lower.starts_with("error:") || lower.starts_with("fatal:"))
            && (lower.contains("signature") || lower.contains("gpg"))
        {
            warnings.push(trimmed.to_string());
            if signature.status == SignatureStatus::Unknown {
                signature.status = SignatureStatus::Error;
                saw_signature = true;
            }
        }
    }

    if !saw_signature {
        signature.status = SignatureStatus::Unsigned;
    } else {
        signature.status = finalize_status(signature.status, signature.trust);
    }

    SignatureReport {
        signature,
        warnings,
        status_lines,
    }
}

/// Body of a `[GNUPG:]` line, after an optional `gpg: ` prefix.
fn gpg_status_body(line: &str) -> Option<&str> {
    let line = line.trim();
    let line = line.strip_prefix("gpg: ").unwrap_or(line);
    line.strip_prefix("[GNUPG:]").map(str::trim)
}

/// Copy one status line into the signature being built.
fn apply_gpg_status(
    signature: &mut CommitSignature,
    status: &GpgStatus,
    saw_signature: &mut bool,
) {
    match status {
        GpgStatus::NewSig => *saw_signature = true,
        GpgStatus::GoodSig { key_id, signer } => {
            *saw_signature = true;
            signature.status = SignatureStatus::Good;
            set_signer(signature, signer);
            set_key_id(signature, key_id);
        }
        GpgStatus::BadSig { key_id, signer } => {
            *saw_signature = true;
            signature.status = SignatureStatus::Bad;
            set_signer(signature, signer);
            set_key_id(signature, key_id);
        }
        GpgStatus::ErrSig { key_id, .. } => {
            *saw_signature = true;
            signature.status = SignatureStatus::Error;
            set_key_id(signature, key_id);
        }
        GpgStatus::NoPubKey { key_id } => {
            *saw_signature = true;
            signature.status = SignatureStatus::MissingKey;
            set_key_id(signature, key_id);
        }
        GpgStatus::ExpKeySig { key_id, signer } => {
            *saw_signature = true;
            signature.status = SignatureStatus::ExpiredKey;
            set_signer(signature, signer);
            set_key_id(signature, key_id);
        }
        GpgStatus::RevKeySig { key_id, signer } => {
            *saw_signature = true;
            signature.status = SignatureStatus::RevokedKey;
            set_signer(signature, signer);
            set_key_id(signature, key_id);
        }
        GpgStatus::ExpSig { key_id, signer } => {
            *saw_signature = true;
            signature.status = SignatureStatus::ExpiredSignature;
            set_signer(signature, signer);
            set_key_id(signature, key_id);
        }
        GpgStatus::ValidSig { fingerprint, .. } => {
            if let Some(fingerprint) = non_empty(fingerprint) {
                signature.key.fingerprint = Some(fingerprint);
            }
        }
        GpgStatus::Trust(level) => signature.trust = Some(*level),
        GpgStatus::SigId(_)
        | GpgStatus::KeyConsidered { .. }
        | GpgStatus::PolicyUrl(_)
        | GpgStatus::Other { .. } => {}
    }
}

/// Parse one human GnuPG or ssh-keygen line.
///
/// Returns whether the line belonged to the signature output.
fn parse_human_line(
    line: &str,
    signature: &mut CommitSignature,
    warnings: &mut Vec<String>,
    saw_signature: &mut bool,
) -> bool {
    let trimmed = line.trim();

    let Some(gpg) = trimmed.strip_prefix("gpg:") else {
        return parse_ssh_line(trimmed, signature, saw_signature);
    };
    let gpg = gpg.trim();

    if let Some(rest) = gpg.strip_prefix("Signature made ") {
        *saw_signature = true;
        let (made, using) = match rest.split_once(" using ") {
            Some((made, using)) => (made, Some(using)),
            None => (rest, None),
        };
        signature.made = non_empty(made);
        if let Some(using) = using {
            apply_using(signature, using);
        }
        return true;
    }
    if let Some(rest) = gpg.strip_prefix("using ") {
        *saw_signature = true;
        apply_using(signature, rest);
        return true;
    }
    if gpg.starts_with("Good signature from ") {
        *saw_signature = true;
        signature.status = SignatureStatus::Good;
        if let Some(name) = quoted(gpg) {
            set_signer(signature, name);
        }
        apply_bracket(signature, gpg);
        return true;
    }
    if gpg.starts_with("BAD signature from ") {
        *saw_signature = true;
        signature.status = SignatureStatus::Bad;
        if let Some(name) = quoted(gpg) {
            set_signer(signature, name);
        }
        return true;
    }
    if gpg.starts_with("Can't check signature") {
        *saw_signature = true;
        signature.status = if gpg.to_ascii_lowercase().contains("no public key") {
            SignatureStatus::MissingKey
        } else {
            SignatureStatus::Error
        };
        return true;
    }
    if gpg.starts_with("Note: This key has expired") {
        if signature.status.is_verified() {
            signature.status = SignatureStatus::ExpiredKey;
        }
        return true;
    }
    if gpg.starts_with("Note: This key has been revoked") {
        if signature.status.is_verified() {
            signature.status = SignatureStatus::RevokedKey;
        }
        return true;
    }
    if gpg.starts_with("Signature expired") {
        *saw_signature = true;
        signature.status = SignatureStatus::ExpiredSignature;
        return true;
    }
    if gpg.starts_with("no valid OpenPGP data")
        || gpg.starts_with("no signature found")
        || gpg.starts_with("invalid packet")
    {
        *saw_signature = true;
        signature.status = SignatureStatus::Error;
        return true;
    }
    if gpg.contains("WARNING") || gpg.contains("no indication") {
        warnings.push(gpg.to_string());
        return true;
    }
    // Other `gpg:` chatter (key blocks, notes) is part of the output but
    // carries no signature state.
    true
}

/// Parse one ssh-keygen signature line.
fn parse_ssh_line(
    line: &str,
    signature: &mut CommitSignature,
    saw_signature: &mut bool,
) -> bool {
    let (status, rest) = if let Some(rest) = line.strip_prefix("Good \"git\" signature for ") {
        (SignatureStatus::Good, rest)
    } else if let Some(rest) = line.strip_prefix("Bad \"git\" signature for ") {
        (SignatureStatus::Bad, rest)
    } else if line.starts_with("Could not verify signature") {
        *saw_signature = true;
        signature.status = SignatureStatus::Error;
        return true;
    } else {
        return false;
    };

    *saw_signature = true;
    signature.status = status;
    let (principal, tail) = match rest.split_once(" with ") {
        Some((principal, tail)) => (principal, tail),
        None => (rest, ""),
    };
    set_signer(signature, principal);
    if let Some((algorithm, key)) = tail.split_once(" key ") {
        if let Some(algorithm) = non_empty(algorithm) {
            signature.key.algorithm = Some(algorithm);
        }
        if let Some(key) = non_empty(key) {
            signature.key.key_id = Some(key);
        }
    }
    true
}

/// Apply the `using <algorithm> key <id>` fragment.
fn apply_using(signature: &mut CommitSignature, text: &str) {
    if let Some((algorithm, key)) = text.rsplit_once(" key ") {
        if let Some(algorithm) = non_empty(algorithm) {
            signature.key.algorithm = Some(algorithm);
        }
        if let Some(key) = non_empty(key) {
            signature.key.key_id = Some(key);
        }
    }
}

/// Apply the `[trust]` or `[expired]` bracket of a `Good signature` line.
fn apply_bracket(signature: &mut CommitSignature, line: &str) {
    let Some(note) = bracket(line) else {
        return;
    };
    if let Some(trust) = TrustLevel::from_bracket(note) {
        signature.trust = Some(trust);
        return;
    }
    let note = note.to_ascii_lowercase();
    if note.starts_with("expired") && signature.status.is_verified() {
        signature.status = SignatureStatus::ExpiredKey;
    } else if note.starts_with("revoked") && signature.status.is_verified() {
        signature.status = SignatureStatus::RevokedKey;
    } else if note.starts_with("invalid") {
        signature.status = SignatureStatus::Error;
    }
}

/// Downgrade a good signature whose key is not trusted.
fn finalize_status(status: SignatureStatus, trust: Option<TrustLevel>) -> SignatureStatus {
    if status != SignatureStatus::Good {
        return status;
    }
    match trust {
        Some(TrustLevel::Marginal | TrustLevel::Never | TrustLevel::Undefined) => {
            SignatureStatus::GoodUntrusted
        }
        _ => SignatureStatus::Good,
    }
}

/// Set the signer when the text is not empty.
fn set_signer(signature: &mut CommitSignature, text: &str) {
    if let Some(text) = non_empty(text) {
        signature.signer = Some(text);
    }
}

/// Set the key id when the text is not empty.
fn set_key_id(signature: &mut CommitSignature, text: &str) {
    if let Some(text) = non_empty(text) {
        signature.key.key_id = Some(text);
    }
}

/// `None` for blank text, otherwise the trimmed text.
fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Text between the first and last double quote.
fn quoted(text: &str) -> Option<&str> {
    let start = text.find('"')? + 1;
    let end = text.rfind('"')?;
    if end <= start {
        return None;
    }
    text.get(start..end)
}

/// Text between the last `[` and the last `]`.
fn bracket(text: &str) -> Option<&str> {
    let start = text.rfind('[')? + 1;
    let end = text.rfind(']')?;
    if end <= start {
        return None;
    }
    text.get(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(text: &str) -> SignatureReport {
        parse_verify_output(text)
    }

    #[test]
    fn git_codes_round_trip() {
        for code in ['G', 'U', 'B', 'X', 'Y', 'R', 'E', 'N', '?'] {
            let status = SignatureStatus::from_git_code(code);
            assert_eq!(status.git_code(), code, "code {code}");
        }
        assert_eq!(
            SignatureStatus::from_git_code('e'),
            SignatureStatus::Error
        );
        assert_eq!(
            SignatureStatus::MissingKey.git_code(),
            'E',
            "a missing key is still an error code for git"
        );
        assert_eq!(
            SignatureStatus::from_git_code('z'),
            SignatureStatus::Unknown
        );
    }

    #[test]
    fn status_predicates() {
        assert!(!SignatureStatus::Unsigned.is_signed());
        assert!(SignatureStatus::Good.is_signed());
        assert!(SignatureStatus::Good.is_trusted());
        assert!(!SignatureStatus::GoodUntrusted.is_trusted());
        assert!(SignatureStatus::GoodUntrusted.is_verified());
        assert!(SignatureStatus::ExpiredKey.is_verified());
        assert!(!SignatureStatus::Bad.is_verified());
        assert!(!SignatureStatus::MissingKey.is_verified());
        assert!(!SignatureStatus::Unknown.is_verified());
    }

    #[test]
    fn trust_words_and_brackets() {
        assert_eq!(
            TrustLevel::from_gpg_word("TRUST_ULTIMATE"),
            Some(TrustLevel::Ultimate)
        );
        assert_eq!(
            TrustLevel::from_gpg_word("trust_fully"),
            Some(TrustLevel::Fully)
        );
        assert_eq!(TrustLevel::from_gpg_word("full"), Some(TrustLevel::Fully));
        assert_eq!(
            TrustLevel::from_bracket("[unknown]"),
            Some(TrustLevel::Undefined)
        );
        assert_eq!(TrustLevel::from_bracket("[ultimate]"), Some(TrustLevel::Ultimate));
        assert_eq!(TrustLevel::from_bracket("marginal"), Some(TrustLevel::Marginal));
        assert_eq!(TrustLevel::from_bracket("[expired]"), None);
        assert_eq!(TrustLevel::from_gpg_word("nonsense"), None);
        assert_eq!(TrustLevel::Ultimate.as_str(), "ultimate");
    }

    #[test]
    fn gpg_status_goods_sig() {
        let status = parse_gpg_status_line(
            "[GNUPG:] GOODSIG 4AEE18F83AFDEB23 Jane Doe <jane@example.com>",
        )
        .unwrap();
        assert_eq!(
            status,
            GpgStatus::GoodSig {
                key_id: "4AEE18F83AFDEB23".to_string(),
                signer: "Jane Doe <jane@example.com>".to_string(),
            }
        );
    }

    #[test]
    fn gpg_status_valid_sig_keeps_timestamp() {
        let status = parse_gpg_status_line(
            "[GNUPG:] VALIDSIG 1234567890ABCDEF1234567890ABCDEF12345678 2026-12-10 1765350862 0 4 0 1 8 00",
        )
        .unwrap();
        assert_eq!(
            status,
            GpgStatus::ValidSig {
                fingerprint: "1234567890ABCDEF1234567890ABCDEF12345678".to_string(),
                timestamp: Some(1765350862),
            }
        );
    }

    #[test]
    fn gpg_status_err_sig_fields() {
        let status =
            parse_gpg_status_line("[GNUPG:] ERRSIG 4AEE18F83AFDEB23 1 8 00 1765350862 9").unwrap();
        match status {
            GpgStatus::ErrSig {
                key_id,
                pka,
                hash,
                class,
                timestamp,
                retcode,
            } => {
                assert_eq!(key_id, "4AEE18F83AFDEB23");
                assert_eq!(pka.as_deref(), Some("1"));
                assert_eq!(hash.as_deref(), Some("8"));
                assert_eq!(class.as_deref(), Some("00"));
                assert_eq!(timestamp, Some(1765350862));
                assert_eq!(retcode, Some(9));
            }
            other => panic!("expected ERRSIG, got {other:?}"),
        }
    }

    #[test]
    fn gpg_status_trust_and_unknown_keyword() {
        assert_eq!(
            parse_gpg_status_line("[GNUPG:] TRUST_FULLY 0 pgp"),
            Some(GpgStatus::Trust(TrustLevel::Fully))
        );
        assert_eq!(
            parse_gpg_status_line("[GNUPG:] SOMETHING_NEW one two"),
            Some(GpgStatus::Other {
                keyword: "SOMETHING_NEW".to_string(),
                rest: "one two".to_string(),
            })
        );
        assert_eq!(
            parse_gpg_status_line("[GNUPG:] TRUST_STRANGE"),
            Some(GpgStatus::Other {
                keyword: "TRUST_STRANGE".to_string(),
                rest: String::new(),
            })
        );
    }

    #[test]
    fn gpg_status_line_needs_the_prefix() {
        assert_eq!(parse_gpg_status_line("GOODSIG 1234 Jane"), None);
        assert_eq!(parse_gpg_status_line(""), None);
        assert_eq!(parse_gpg_status_line("[GNUPG:]"), None);
        // An optional `gpg: ` prefix is accepted.
        assert!(parse_gpg_status_line("gpg: [GNUPG:] NEWSIG").is_some());
    }

    #[test]
    fn good_signature_with_ultimate_trust() {
        let text = r#"commit 8f3c2a1d9e4b5f60718293a4b5c6d7e8f9012345
gpg: Signature made Tue 10 Dec 2026 09:14:22 AM CET
gpg:                using RSA key 4AEE18F83AFDEB23
gpg: Good signature from "Jane Doe <jane@example.com>" [ultimate]
Author: Jane Doe <jane@example.com>
Date:   Tue Dec 10 09:14:22 2026 +0100

    Fix the parser
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::Good);
        assert_eq!(
            report.signature.signer.as_deref(),
            Some("Jane Doe <jane@example.com>")
        );
        assert_eq!(report.signature.key.algorithm.as_deref(), Some("RSA"));
        assert_eq!(
            report.signature.key.key_id.as_deref(),
            Some("4AEE18F83AFDEB23")
        );
        assert_eq!(report.signature.trust, Some(TrustLevel::Ultimate));
        assert_eq!(
            report.signature.made.as_deref(),
            Some("Tue 10 Dec 2026 09:14:22 AM CET")
        );
        assert!(report.warnings.is_empty());
        assert_eq!(
            report.summary(),
            "trusted signature from Jane Doe <jane@example.com>"
        );
    }

    #[test]
    fn good_signature_with_unknown_trust_is_untrusted() {
        let text = r#"gpg: Signature made Wed 11 Dec 2026 03:00:00 PM UTC
gpg:                using ED25519 key 9F2C55AA10BB33CC
gpg: Good signature from "Someone Else <someone@example.org>" [unknown]
gpg: WARNING: This key is not certified with a trusted signature!
gpg:          There is no indication that the signature belongs to the owner.
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::GoodUntrusted);
        assert_eq!(report.signature.trust, Some(TrustLevel::Undefined));
        assert_eq!(report.warnings.len(), 2);
        assert!(report.warnings[0].contains("not certified"));
        assert_eq!(
            report.summary(),
            "signature from Someone Else <someone@example.org> (untrusted key)"
        );
    }

    #[test]
    fn fully_trusted_key_stays_good() {
        let text = "gpg: Good signature from \"A <a@x>\" [full]\n";
        assert_eq!(report(text).signature.status, SignatureStatus::Good);
    }

    #[test]
    fn bad_signature() {
        let text = r#"gpg: Signature made Tue 10 Dec 2026 09:14:22 AM CET
gpg:                using RSA key DEADBEEFDEADBEEF
gpg: BAD signature from "Mallory <mallory@example.com>" [unknown]
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::Bad);
        assert_eq!(report.signature.signer.as_deref(), Some("Mallory <mallory@example.com>"));
        assert_eq!(report.summary(), "bad signature from Mallory <mallory@example.com>");
    }

    #[test]
    fn missing_public_key() {
        let text = r#"gpg: Signature made Tue 10 Dec 2026 09:14:22 AM CET
gpg:                using RSA key 0123456789ABCDEF
gpg: Can't check signature: No public key
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::MissingKey);
        assert_eq!(report.signature.key.short_id().as_deref(), Some("0123456789ABCDEF"));
        assert_eq!(
            report.summary(),
            "signature from unknown signer (public key 0123456789ABCDEF missing)"
        );
    }

    #[test]
    fn expired_key_from_bracket_and_note() {
        let text = r#"gpg: Signature made Tue 10 Dec 2026 09:14:22 AM CET
gpg:                using RSA key ABCDEF0123456789
gpg: Good signature from "Old Key <old@example.com>" [expired]
gpg: Note: This key has expired!
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::ExpiredKey);
        assert_eq!(report.summary(), "signature from Old Key <old@example.com> (key expired)");
    }

    #[test]
    fn revoked_key_from_bracket() {
        let text = "gpg: Good signature from \"Revoked <r@example.com>\" [revoked]\n";
        assert_eq!(report(text).signature.status, SignatureStatus::RevokedKey);
    }

    #[test]
    fn raw_status_lines_are_folded_into_the_report() {
        let text = r#"[GNUPG:] NEWSIG
[GNUPG:] KEY_CONSIDERED ABCDEF0123456789 0
[GNUPG:] SIG_ID abcdef
[GNUPG:] GOODSIG 4AEE18F83AFDEB23 Jane Doe <jane@example.com>
[GNUPG:] VALIDSIG 1234567890ABCDEF1234567890ABCDEF12345678 2026-12-10 1765350862 0 4 0 1 8 00
[GNUPG:] TRUST_ULTIMATE 0 pgp
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::Good);
        assert_eq!(report.signature.trust, Some(TrustLevel::Ultimate));
        assert_eq!(
            report.signature.key.fingerprint.as_deref(),
            Some("1234567890ABCDEF1234567890ABCDEF12345678")
        );
        assert_eq!(report.status_lines.len(), 6);
        assert!(report.is_signed());
    }

    #[test]
    fn raw_status_marginal_trust_marks_untrusted() {
        let text = "[GNUPG:] GOODSIG 1234 Jane\n[GNUPG:] TRUST_MARGINAL 0 pgp\n";
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::GoodUntrusted);
    }

    #[test]
    fn ssh_signature() {
        let text = r#"commit abc1234
Good "git" signature for jane@example.com with ED25519 key SHA256:Qm9va2Vk
Author: Jane Doe <jane@example.com>
"#;
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::Good);
        assert_eq!(report.signature.signer.as_deref(), Some("jane@example.com"));
        assert_eq!(report.signature.key.algorithm.as_deref(), Some("ED25519"));
        assert_eq!(report.signature.key.key_id.as_deref(), Some("SHA256:Qm9va2Vk"));
        assert_eq!(report.signature.trust, None);
    }

    #[test]
    fn ssh_bad_signature() {
        let text = "Bad \"git\" signature for eve@example.com with RSA key SHA256:abc\n";
        let report = report(text);
        assert_eq!(report.signature.status, SignatureStatus::Bad);
        assert_eq!(report.signature.key.algorithm.as_deref(), Some("RSA"));
    }

    #[test]
    fn empty_and_unrelated_text_is_unsigned() {
        for text in ["", "Author: Jane\n\n    message only\n"] {
            let report = report(text);
            assert_eq!(report.signature.status, SignatureStatus::Unsigned);
            assert!(!report.is_signed());
            assert_eq!(report.summary(), "no signature");
        }
    }

    #[test]
    fn log_splits_commits_in_order() {
        let text = r#"commit aaa111
gpg: Good signature from "A <a@x>" [ultimate]

commit bbb222
Author: B <b@x>
Date:   today

    a message

commit ccc333
gpg: BAD signature from "C <c@x>" [unknown]
"#;
        let commits = parse_log_show_signature(text);
        assert_eq!(commits.len(), 3);
        assert_eq!(commits[0].hash, "aaa111");
        assert_eq!(commits[0].report.signature.status, SignatureStatus::Good);
        assert_eq!(commits[1].hash, "bbb222");
        assert_eq!(commits[1].report.signature.status, SignatureStatus::Unsigned);
        assert_eq!(commits[2].hash, "ccc333");
        assert_eq!(commits[2].report.signature.status, SignatureStatus::Bad);
    }

    #[test]
    fn log_ignores_preamble_and_decorations() {
        let text = r#"preamble that belongs to nobody
commit 123456 (HEAD -> main, origin/main)
gpg: Good signature from "A <a@x>" [ultimate]
"#;
        let commits = parse_log_show_signature(text);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "123456");
        assert_eq!(commits[0].report.signature.status, SignatureStatus::Good);
    }

    #[test]
    fn log_accepts_bom_and_crlf() {
        let text = "\u{feff}commit abc\r\n[GNUPG:] GOODSIG 1234 Jane\r\n[GNUPG:] TRUST_ULTIMATE 0 pgp\r\n";
        let commits = parse_log_show_signature(text);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].report.signature.status, SignatureStatus::Good);
    }

    #[test]
    fn format_fields_parse() {
        let signature =
            parse_format_fields("G\tJane Doe <jane@example.com>\t4AEE18F83AFDEB23\t1234\tultimate")
                .unwrap();
        assert_eq!(signature.status, SignatureStatus::Good);
        assert_eq!(signature.signer.as_deref(), Some("Jane Doe <jane@example.com>"));
        assert_eq!(signature.key.key_id.as_deref(), Some("4AEE18F83AFDEB23"));
        assert_eq!(signature.key.fingerprint.as_deref(), Some("1234"));
        assert_eq!(signature.trust, Some(TrustLevel::Ultimate));
    }

    #[test]
    fn format_fields_tolerate_missing_tail() {
        let signature = parse_format_fields("N").unwrap();
        assert_eq!(signature.status, SignatureStatus::Unsigned);
        assert!(signature.signer.is_none());
        assert!(signature.key.is_empty());
        assert!(signature.trust.is_none());
    }

    #[test]
    fn format_fields_reject_bad_code() {
        assert_eq!(parse_format_fields(""), None);
        assert_eq!(parse_format_fields("GG\tJane"), None);
        assert_eq!(parse_format_fields("\tJane"), None);
    }

    #[test]
    fn key_short_id_prefers_the_fingerprint() {
        let key = KeyInfo {
            algorithm: Some("RSA".to_string()),
            key_id: Some("4AEE18F83AFDEB23".to_string()),
            fingerprint: Some("1234 5678 90AB CDEF".to_string()),
        };
        assert_eq!(key.short_id().as_deref(), Some("1234567890ABCDEF"));
        let empty = KeyInfo::default();
        assert!(empty.is_empty());
        assert_eq!(empty.short_id(), None);
    }

    #[test]
    fn signature_made_can_carry_using_on_one_line() {
        let report = report("gpg: Signature made Tue 10 Dec 2026 using ECDSA key ABCDEF0123456789\n");
        assert_eq!(report.signature.made.as_deref(), Some("Tue 10 Dec 2026"));
        assert_eq!(report.signature.key.algorithm.as_deref(), Some("ECDSA"));
        assert_eq!(report.signature.key.key_id.as_deref(), Some("ABCDEF0123456789"));
    }

    #[test]
    fn invalid_bracket_note_marks_error() {
        let report = report("gpg: Good signature from \"X <x@y>\" [invalid]\n");
        assert_eq!(report.signature.status, SignatureStatus::Error);
    }

    #[test]
    fn git_error_lines_become_warnings() {
        let report = report("error: gpg failed to sign the data\nfatal: failed to write commit object\n");
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.signature.status, SignatureStatus::Error);
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "gpg:",
            "gpg: ",
            "gpg: Signature made ",
            "gpg: using key",
            "gpg: using RSA key ",
            "gpg: Good signature from ",
            "gpg: Good signature from \"",
            "gpg: Good signature from \"unterminated",
            "gpg: Good signature from \"\" [",
            "gpg: BAD signature from",
            "gpg: Can't check signature",
            "gpg: Note: This key has expired",
            "[GNUPG:]",
            "[GNUPG:] GOODSIG",
            "[GNUPG:] VALIDSIG",
            "[GNUPG:] ERRSIG notanumber",
            "[GNUPG:] TRUST_",
            "[GNUPG:] KEY_CONSIDERED",
            "commit",
            "commit ",
            "commit    ",
            "Good \"git\" signature for ",
            "Good \"git\" signature for x with  key ",
            "gpg: Good signature from \"日本語 <日本@例え.jp>\" [ultimate]",
            "\u{feff}[GNUPG:] GOODSIG 1234",
            "\r\n\r\n[GNUPG:] NEWSIG\r\n",
            "gpg: Signature made \u{1F600}",
            "%%%[[[]]]\"\"\"",
        ];
        for sample in samples {
            let report = parse_verify_output(sample);
            let _ = report.summary();
            let _ = parse_gpg_status(sample);
            let _ = parse_log_show_signature(sample);
            let _ = parse_format_fields(sample);
        }
    }
}
