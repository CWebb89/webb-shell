use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_TARGET_LEN: usize = 256;
pub const MAX_TOKEN_LEN: usize = 128;
pub const MAX_SEARCH_QUERY_LEN: usize = 256;
pub const MAX_OUTPUT_BYTES: usize = 32 * 1024;
pub const MAX_HISTORY: usize = 25;
pub const MAX_LOG_OUTPUT_CHARS: usize = 2048;
pub const MAX_PROGRESS_PERSIST_INTERVAL_MS: u64 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Install,
    Remove,
    Rebuild,
    Update,
    Rollback,
}

impl OperationKind {
    pub fn parse(value: &str) -> Result<Self, OperationError> {
        match value {
            "install" => Ok(Self::Install),
            "remove" => Ok(Self::Remove),
            "rebuild" => Ok(Self::Rebuild),
            "update" => Ok(Self::Update),
            "rollback" => Ok(Self::Rollback),
            _ => Err(OperationError::invalid(
                "unknown_operation",
                "Unsupported operation",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Remove => "remove",
            Self::Rebuild => "rebuild",
            Self::Update => "update",
            Self::Rollback => "rollback",
        }
    }

    pub fn requires_target(self) -> bool {
        matches!(self, Self::Install | Self::Remove)
    }

    pub fn modifies_system(self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Queued,
    AwaitingAuthorization,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}

impl OperationState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::AwaitingAuthorization | Self::Running
        )
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        use OperationState::*;

        matches!(
            (self, next),
            (Queued, AwaitingAuthorization)
                | (Queued, Cancelled)
                | (Queued, Interrupted)
                | (AwaitingAuthorization, Running)
                | (AwaitingAuthorization, Failed)
                | (AwaitingAuthorization, Cancelled)
                | (AwaitingAuthorization, Interrupted)
                | (Running, Succeeded)
                | (Running, Failed)
                | (Running, Interrupted)
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::AwaitingAuthorization => "awaiting_authorization",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationError {
    pub code: &'static str,
    pub message: String,
}

impl OperationError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(code, message)
    }

    pub fn format(&self) -> String {
        format!("{}: {}", self.code, self.message)
    }
}

pub fn validate_kind_and_shape(kind: &str, target: &str) -> Result<OperationKind, OperationError> {
    let kind = OperationKind::parse(kind)?;
    let target = target.trim();

    if target.len() > MAX_TARGET_LEN {
        return Err(OperationError::invalid(
            "invalid_target",
            "Package or operation target is too long",
        ));
    }

    if target.chars().any(char::is_control) {
        return Err(OperationError::invalid(
            "invalid_target",
            "Target contains control characters",
        ));
    }

    if kind.requires_target() && target.is_empty() {
        return Err(OperationError::invalid(
            "invalid_target",
            "This operation requires a package target",
        ));
    }

    if !kind.requires_target() && !target.is_empty() {
        return Err(OperationError::invalid(
            "invalid_target",
            "This operation does not accept a target",
        ));
    }

    Ok(kind)
}

pub fn validate_token(token: &str) -> Result<(), OperationError> {
    if token.is_empty() || token.len() > MAX_TOKEN_LEN {
        return Err(OperationError::invalid(
            "invalid_token",
            "Request token is missing or too long",
        ));
    }

    if !token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(OperationError::invalid(
            "invalid_token",
            "Request token contains invalid characters",
        ));
    }

    Ok(())
}

pub fn validate_search_query(query: &str) -> Result<&str, OperationError> {
    let query = query.trim();

    if query.len() > MAX_SEARCH_QUERY_LEN {
        return Err(OperationError::invalid(
            "invalid_query",
            "Search query is too long",
        ));
    }

    if query.chars().any(|c| c.is_control()) {
        return Err(OperationError::invalid(
            "invalid_query",
            "Search query contains control characters",
        ));
    }

    Ok(query)
}

pub fn is_valid_nix_attribute(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_TARGET_LEN {
        return false;
    }

    value.split('.').all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

pub fn is_valid_arch_package(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_TARGET_LEN {
        return false;
    }

    if value.starts_with('-') || value.contains('/') {
        return false;
    }

    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'.' | b'+' | b'_' | b'-' | b':'))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationRecord {
    pub id: String,
    #[serde(default)]
    pub request_token: String,
    pub kind: OperationKind,
    pub target: String,
    pub state: OperationState,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller_uid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub output_truncated: bool,
    #[serde(default)]
    pub output_incomplete: bool,
    #[serde(default)]
    pub outcome_recorded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_success: Option<bool>,
    #[serde(default)]
    pub outcome_uncertain: bool,
    #[serde(skip)]
    pub cancel_requested: bool,
    #[serde(skip)]
    pub subject_bus_name: String,
}

impl OperationRecord {
    pub fn try_transition(&mut self, state: OperationState, now: u64) -> bool {
        if !self.state.can_transition_to(state) {
            return false;
        }

        self.state = state;
        self.updated_at = now;

        if state == OperationState::Running && self.started_at.is_none() {
            self.started_at = Some(now);
        }

        if state.is_terminal() {
            self.finished_at = Some(now);
        }

        true
    }

    pub fn transition(&mut self, state: OperationState, now: u64) {
        let _ = self.try_transition(state, now);
    }

    pub fn force_state(&mut self, state: OperationState, now: u64) {
        self.state = state;
        self.updated_at = now;

        if state == OperationState::Running && self.started_at.is_none() {
            self.started_at = Some(now);
        }

        if state.is_terminal() {
            self.finished_at = Some(now);
        }
    }

    pub fn set_error(&mut self, code: &str, message: impl Into<String>) {
        self.error_code = Some(code.to_string());
        self.error = Some(sanitize_text(&message.into()));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DistributionCapabilities {
    pub os: String,
    pub backend: String,
    pub declarative: bool,
    pub search: bool,
    pub selected_packages: bool,
    pub generations: bool,
    pub operations: Vec<String>,
    #[serde(default)]
    pub selected_packages_scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesView {
    #[serde(flatten)]
    pub distribution: DistributionCapabilities,
    pub supported: bool,
    pub transport: String,
    pub admin_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_error: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct BoundedBuffer {
    data: Vec<u8>,
    limit: usize,
    truncated: bool,
}

impl BoundedBuffer {
    pub fn new(limit: usize) -> Self {
        Self {
            data: Vec::new(),
            limit,
            truncated: false,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) {
        let remaining = self.limit.saturating_sub(self.data.len());

        if chunk.len() > remaining {
            let take = remaining.min(chunk.len());
            if take > 0 {
                self.data.extend_from_slice(&chunk[..take]);
            }
            self.truncated = true;
        } else if !chunk.is_empty() {
            self.data.extend_from_slice(chunk);
        }
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    pub fn raw_len(&self) -> usize {
        self.data.len()
    }

    pub fn finish(&self) -> String {
        let mut text = sanitize_text(&String::from_utf8_lossy(&self.data));

        if self.truncated {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str("[output truncated]");
        }

        text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnsiState {
    Normal,
    Escape,
    Csi,
    Osc,
    OscEscape,
}

#[derive(Debug, Clone)]
pub struct StreamingSanitizer {
    pending_utf8: Vec<u8>,
    state: AnsiState,
    pending_cr: bool,
    emitted: String,
}

impl Default for StreamingSanitizer {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingSanitizer {
    pub fn new() -> Self {
        Self {
            pending_utf8: Vec::new(),
            state: AnsiState::Normal,
            pending_cr: false,
            emitted: String::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.emitted.clear();
        self.pending_utf8.extend_from_slice(bytes);

        let mut consumed = 0usize;
        while consumed < self.pending_utf8.len() {
            match std::str::from_utf8(&self.pending_utf8[consumed..]) {
                Ok(text) => {
                    let len = text.len();
                    let owned = text.to_string();
                    consumed += len;
                    self.feed_str(&owned);
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    if valid > 0 {
                        let owned =
                            String::from_utf8_lossy(&self.pending_utf8[consumed..consumed + valid])
                                .to_string();
                        consumed += valid;
                        self.feed_str(&owned);
                    }

                    match error.error_len() {
                        Some(invalid_len) => {
                            let owned = String::from_utf8_lossy(
                                &self.pending_utf8[consumed..consumed + invalid_len],
                            )
                            .to_string();
                            consumed += invalid_len;
                            self.feed_str(&owned);
                        }
                        None => break,
                    }
                }
            }
        }

        if consumed > 0 {
            self.pending_utf8.drain(..consumed);
        }

        std::mem::take(&mut self.emitted)
    }

    pub fn finish(&mut self) -> String {
        self.emitted.clear();
        if !self.pending_utf8.is_empty() {
            let text = String::from_utf8_lossy(&self.pending_utf8).to_string();
            self.pending_utf8.clear();
            self.feed_str(&text);
        }
        if self.pending_cr {
            self.pending_cr = false;
            self.emitted.push('\n');
        }
        std::mem::take(&mut self.emitted)
    }

    fn feed_str(&mut self, text: &str) {
        for c in text.chars() {
            if self.pending_cr {
                self.pending_cr = false;
                self.emitted.push('\n');
                if c == '\n' {
                    continue;
                }
            }

            match self.state {
                AnsiState::Normal => {
                    if c == '\u{1b}' {
                        self.state = AnsiState::Escape;
                    } else if c == '\r' {
                        self.pending_cr = true;
                    } else if !c.is_control() || c == '\n' || c == '\t' {
                        self.emitted.push(c);
                    }
                }
                AnsiState::Escape => {
                    if c == '[' {
                        self.state = AnsiState::Csi;
                    } else if c == ']' {
                        self.state = AnsiState::Osc;
                    } else {
                        self.state = AnsiState::Normal;
                    }
                }
                AnsiState::Csi => {
                    if ('@'..='~').contains(&c) {
                        self.state = AnsiState::Normal;
                    }
                }
                AnsiState::Osc => {
                    if c == '\u{7}' {
                        self.state = AnsiState::Normal;
                    } else if c == '\u{1b}' {
                        self.state = AnsiState::OscEscape;
                    }
                }
                AnsiState::OscEscape => {
                    self.state = if c == '\\' {
                        AnsiState::Normal
                    } else {
                        AnsiState::Osc
                    };
                }
            }
        }
    }
}

pub fn append_limited_output(output: &mut String, truncated: &mut bool, chunk: &str) {
    append_bounded_output(output, truncated, chunk, MAX_OUTPUT_BYTES);
}

pub fn append_bounded_output(output: &mut String, truncated: &mut bool, chunk: &str, limit: usize) {
    if chunk.is_empty() {
        return;
    }

    let clean = sanitize_text(chunk);

    if output.len() + clean.len() > limit {
        let remaining = limit.saturating_sub(output.len());
        let mut cut = remaining.min(clean.len());

        while cut > 0 && !clean.is_char_boundary(cut) {
            cut -= 1;
        }

        output.push_str(&clean[..cut]);
        *truncated = true;
    } else {
        output.push_str(&clean);
    }
}

pub fn sanitize_text(input: &str) -> String {
    let mut normalized = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];

        if c == '\u{1b}' {
            i += 1;

            if i < chars.len() && chars[i] == '[' {
                i += 1;

                while i < chars.len() {
                    let next = chars[i];
                    i += 1;

                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            } else if i < chars.len() && chars[i] == ']' {
                i += 1;

                while i < chars.len() {
                    let next = chars[i];
                    i += 1;

                    if next == '\u{7}' {
                        break;
                    }

                    if next == '\u{1b}' && i < chars.len() && chars[i] == '\\' {
                        i += 1;
                        break;
                    }
                }
            }

            continue;
        }

        if c == '\r' {
            if i + 1 < chars.len() && chars[i + 1] == '\n' {
                i += 2;
            } else {
                i += 1;
            }
            normalized.push('\n');
            continue;
        }

        if !c.is_control() || c == '\n' || c == '\t' {
            normalized.push(c);
        }

        i += 1;
    }

    normalized
}

pub fn truncate_for_log(input: &str) -> String {
    let clean = sanitize_text(input);
    let mut result = String::new();

    for c in clean.chars().take(MAX_LOG_OUTPUT_CHARS) {
        result.push(c);
    }

    if clean.chars().count() > MAX_LOG_OUTPUT_CHARS {
        result.push_str("\n[log truncated]");
    }

    result
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_operations() {
        assert_eq!(
            OperationKind::parse("install").unwrap(),
            OperationKind::Install
        );
        assert_eq!(
            OperationKind::parse("remove").unwrap(),
            OperationKind::Remove
        );
        assert_eq!(
            OperationKind::parse("rebuild").unwrap(),
            OperationKind::Rebuild
        );
        assert_eq!(
            OperationKind::parse("update").unwrap(),
            OperationKind::Update
        );
        assert_eq!(
            OperationKind::parse("rollback").unwrap(),
            OperationKind::Rollback
        );
    }

    #[test]
    fn rejects_unknown_operation() {
        let error = OperationKind::parse("shell").unwrap_err();
        assert_eq!(error.code, "unknown_operation");
    }

    #[test]
    fn validates_nix_attributes() {
        assert!(is_valid_nix_attribute("hello"));
        assert!(is_valid_nix_attribute("python3Packages.numpy"));
        assert!(is_valid_nix_attribute("freecad-qt6"));
        assert!(!is_valid_nix_attribute(""));
        assert!(!is_valid_nix_attribute("hello world"));
        assert!(!is_valid_nix_attribute("hello;rm"));
        assert!(!is_valid_nix_attribute("hello..world"));
        assert!(!is_valid_nix_attribute(".hello"));
        assert!(!is_valid_nix_attribute("hello/../world"));
    }

    #[test]
    fn validates_arch_package_names() {
        assert!(is_valid_arch_package("firefox"));
        assert!(is_valid_arch_package("python-pip"));
        assert!(is_valid_arch_package("gtk3+"));
        assert!(is_valid_arch_package("foo@bar"));
        assert!(!is_valid_arch_package("-Syu"));
        assert!(!is_valid_arch_package("firefox;rm"));
        assert!(!is_valid_arch_package("aur/firefox"));
        assert!(!is_valid_arch_package(""));
    }

    #[test]
    fn validates_operation_shape() {
        assert_eq!(
            validate_kind_and_shape("install", " hello ").unwrap(),
            OperationKind::Install
        );
        assert!(validate_kind_and_shape("rebuild", "").is_ok());
        assert!(validate_kind_and_shape("rebuild", "target").is_err());
        assert!(validate_kind_and_shape("install", "").is_err());
        assert!(validate_kind_and_shape("install", "bad\ntarget").is_err());
    }

    #[test]
    fn validates_tokens() {
        assert!(validate_token("abc-123_uuid.1:2").is_ok());
        assert!(validate_token("").is_err());
        assert!(validate_token("has space").is_err());
        assert!(validate_token(&"a".repeat(MAX_TOKEN_LEN + 1)).is_err());
    }

    #[test]
    fn bounds_output_buffer() {
        let mut buffer = BoundedBuffer::new(8);
        buffer.push(b"hello ");
        buffer.push(b"world");
        assert_eq!(buffer.raw_len(), 8);
        assert!(buffer.is_truncated());
        assert!(buffer.finish().starts_with("hello wo"));
        assert!(buffer.finish().contains("[output truncated]"));
    }

    #[test]
    fn strips_control_characters_and_ansi() {
        let raw = "\u{1b}[31merror\u{1b}[0m\r\nline\u{0}ok";
        assert_eq!(sanitize_text(raw), "error\nlineok");
    }

    #[test]
    fn streaming_sanitizer_handles_split_utf8_and_ansi() {
        let bytes = "\u{1b}[31mhéllo\u{1b}[0m".as_bytes();
        let mut sanitizer = StreamingSanitizer::new();
        let mut output = String::new();
        for chunk in bytes.chunks(1) {
            output.push_str(&sanitizer.push(chunk));
        }
        output.push_str(&sanitizer.finish());
        assert_eq!(output, "héllo");
    }

    #[test]
    fn streaming_sanitizer_handles_crlf_split() {
        let mut sanitizer = StreamingSanitizer::new();
        let mut output = String::new();
        output.push_str(&sanitizer.push(b"a\r"));
        output.push_str(&sanitizer.push(b"\nb"));
        output.push_str(&sanitizer.finish());
        assert_eq!(output, "a\nb");
    }

    #[test]
    fn limits_operation_output_append() {
        let mut output = String::new();
        let mut truncated = false;
        append_limited_output(
            &mut output,
            &mut truncated,
            &"a".repeat(MAX_OUTPUT_BYTES + 10),
        );
        assert_eq!(output.len(), MAX_OUTPUT_BYTES);
        assert!(truncated);
    }

    #[test]
    fn legal_state_transitions_are_enforced() {
        use OperationState::*;
        assert!(Queued.can_transition_to(AwaitingAuthorization));
        assert!(Queued.can_transition_to(Cancelled));
        assert!(Queued.can_transition_to(Interrupted));
        assert!(!Queued.can_transition_to(Running));
        assert!(AwaitingAuthorization.can_transition_to(Running));
        assert!(AwaitingAuthorization.can_transition_to(Failed));
        assert!(AwaitingAuthorization.can_transition_to(Cancelled));
        assert!(Running.can_transition_to(Succeeded));
        assert!(Running.can_transition_to(Failed));
        assert!(Running.can_transition_to(Interrupted));
        for terminal in [Succeeded, Failed, Cancelled, Interrupted] {
            assert!(!terminal.can_transition_to(Running));
            assert!(!terminal.can_transition_to(Succeeded));
        }
    }

    #[test]
    fn state_transitions_are_terminal_aware() {
        let mut op = OperationRecord {
            id: "op".into(),
            request_token: "tok".into(),
            kind: OperationKind::Rebuild,
            target: "".into(),
            state: OperationState::Queued,
            created_at: 1,
            updated_at: 1,
            started_at: None,
            finished_at: None,
            caller_uid: Some(1000),
            actor: None,
            authorized: None,
            exit_code: None,
            error_code: None,
            error: None,
            output: String::new(),
            output_truncated: false,
            output_incomplete: false,
            outcome_recorded: false,
            outcome_success: None,
            outcome_uncertain: false,
            cancel_requested: false,
            subject_bus_name: String::new(),
        };

        assert!(!op.state.is_terminal());
        assert!(!op.try_transition(OperationState::Running, 2));
        assert!(op.try_transition(OperationState::AwaitingAuthorization, 2));
        assert!(op.try_transition(OperationState::Running, 3));
        assert_eq!(op.started_at, Some(3));
        assert!(op.try_transition(OperationState::Succeeded, 4));
        assert_eq!(op.finished_at, Some(4));
        assert!(op.state.is_terminal());
        assert!(!op.try_transition(OperationState::Failed, 5));
    }
}
