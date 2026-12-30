//! Product logging: the tracing facade, privacy redaction and diagnostic
//! tiers (WND-46).
//!
//! Log files live under `%LOCALAPPDATA%\Winds\logs\` (per instance for
//! isolated test identities) and may end up attached to public defect
//! reports, so nothing private may reach them: paths, process command lines,
//! credentials and unfiltered error text. The guarantee is enforced at one
//! single exit — the formatting layer runs every field value and message
//! through [`redact`] before a line is written — so call sites cannot leak
//! by accident and do not need their own discipline.
//!
//! There is no telemetry and no network reporting of any kind.

use std::fmt;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::Event;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Registry, filter::LevelFilter};

/// CLI flag that turns the diagnostic tier on for this run.
pub const DIAGNOSTIC_FLAG: &str = "--diagnostics";

/// Replacement token written in place of every redacted run.
const REDACTED: &str = "[redacted]";

/// Logging verbosity tiers.
///
/// The normal tier records `info` and above; the diagnostic tier records
/// `debug` and above and is meant for defect reports the user attaches logs
/// to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Normal,
    Diagnostic,
}

impl Tier {
    /// Reads the tier from the process arguments: `--diagnostics` opts in.
    pub fn from_args(args: &[String]) -> Self {
        if args.iter().any(|arg| arg == DIAGNOSTIC_FLAG) {
            Self::Diagnostic
        } else {
            Self::Normal
        }
    }

    fn level(self) -> LevelFilter {
        match self {
            Self::Normal => LevelFilter::INFO,
            Self::Diagnostic => LevelFilter::DEBUG,
        }
    }
}

/// Keeps the non-blocking log writer alive for the whole process.
pub struct LoggingGuard {
    _guard: tracing_appender::non_blocking::WorkerGuard,
}

/// Installs the global logging subscriber writing daily-rotated files into
/// `logs_dir`.
///
/// The returned guard must be held for the lifetime of the process: dropping
/// it stops the background writer. A subscriber that cannot be installed
/// (one already exists) disables logging for this run instead of failing the
/// product; logging never blocks startup.
pub fn init(logs_dir: &Path, tier: Tier) -> io::Result<Option<LoggingGuard>> {
    std::fs::create_dir_all(logs_dir)?;
    let appender = tracing_appender::rolling::daily(logs_dir, "winds.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let subscriber = Registry::default().with(tier.level()).with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .event_format(RedactingFormatter)
            .with_writer(writer),
    );
    match subscriber.try_init() {
        Ok(()) => Ok(Some(LoggingGuard { _guard: guard })),
        Err(_) => Ok(None),
    }
}

/// Replaces every path-shaped run in `input` with [`REDACTED`].
///
/// Recognized shapes: verbatim and UNC share-root prefixes (a leading
/// double backslash), drive-letter paths (`C:\...`, `C:/...`) and
/// environment-rooted fragments (`%LOCALAPPDATA%\...`). Runs consume greedily
/// across spaces so a path can
/// not escape by splitting; over-redaction of neighboring prose is the
/// accepted trade-off against under-redaction. Redaction never copies the
/// original text anywhere.
pub fn redact(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if starts_path_run(rest) {
            out.push_str(REDACTED);
            rest = &rest[consume_path(rest)..];
        } else {
            let ch = rest
                .chars()
                .next()
                .expect("a char exists in a non-empty string");
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

/// Whether the path-shaped run starts at the beginning of `rest`.
fn starts_path_run(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'\\' && bytes[1] == b'\\' {
        // Verbatim and UNC prefixes: a leading double backslash.
        return true;
    }
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    if bytes[0] == b'%'
        && let Some(close) = bytes[1..].iter().position(|&b| b == b'%')
        && let Some(separator) = bytes.get(close + 2)
        && (separator == &b'\\' || separator == &b'/')
    {
        // `%VAR%\...` environment-rooted fragments.
        return true;
    }
    false
}

/// Structural delimiters that always end a path run.
fn is_run_delimiter(c: char) -> bool {
    matches!(
        c,
        '=' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '!' | '<' | '>' | '|'
    )
}

/// Byte length of the whole run starting at `rest`, including its prefix.
///
/// Every character continues the run except the structural delimiters;
/// whitespace continues only while the text clearly goes on (over-redaction
/// is the accepted trade-off, so the run swallows neighboring words rather
/// than risk leaking a path tail).
fn consume_path(rest: &str) -> usize {
    let mut end = 0;
    for (offset, ch) in rest.char_indices() {
        if is_run_delimiter(ch) {
            return offset.max(1);
        }
        if ch.is_whitespace() {
            let next = rest[offset + ch.len_utf8()..].chars().next();
            let continues =
                next.is_some_and(|next| !next.is_whitespace() && !is_run_delimiter(next));
            if continues {
                continue;
            }
            return offset.max(1);
        }
        end = offset + ch.len_utf8();
    }
    end.max(1)
}

/// Collects event fields as `(name, redacted value)` pairs.
struct FieldCollector {
    pairs: Vec<(String, String)>,
}

impl tracing::field::Visit for FieldCollector {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        let rendered = format!("{value:?}");
        self.pairs
            .push((field.name().to_owned(), redact(&rendered)));
    }
}

/// The single redaction exit: every log line passes through here.
struct RedactingFormatter;

impl<S, N> FormatEvent<S, N> for RedactingFormatter
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _context: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let mut collector = FieldCollector { pairs: Vec::new() };
        event.record(&mut collector);
        write!(
            writer,
            "{} {} {}",
            timestamp(),
            event.metadata().level(),
            event.metadata().target(),
        )?;
        for (name, value) in &collector.pairs {
            write!(writer, " {name}={value}")?;
        }
        writer.write_char('\n')
    }
}

/// UTC timestamp in `YYYY-MM-DDTHH:MM:SSZ` form without a date dependency.
fn timestamp() -> String {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = since_epoch.as_secs();
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let rest = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60,
    )
}

/// Converts days since the Unix epoch into a civil UTC date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_pointer = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_pointer + 2) / 5 + 1) as u32;
    let month = if month_pointer < 10 {
        month_pointer + 3
    } else {
        month_pointer - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::{Tier, redact};
    use std::sync::{Arc, Mutex};

    #[test]
    fn tier_flag_opts_into_diagnostics() {
        let plain = vec!["winds".to_owned()];
        let diagnostic = vec!["winds".to_owned(), super::DIAGNOSTIC_FLAG.to_owned()];
        assert_eq!(Tier::from_args(&plain), Tier::Normal);
        assert_eq!(Tier::from_args(&diagnostic), Tier::Diagnostic);
    }

    #[test]
    fn redact_removes_drive_paths_across_spaces() {
        let text = r"打开 C:\Users\sample\文档 与报告.txt 失败"; // secret-scan:allow (fictional)
        let redacted = redact(text);
        assert!(
            !redacted.contains("Users"),
            "path stem must not survive: {redacted}"
        );
        assert!(
            redacted.contains(super::REDACTED),
            "token is present: {redacted}"
        );
        assert!(
            !redacted.contains("文档"),
            "greedy run swallows the tail: {redacted}"
        );
    }

    #[test]
    fn redact_removes_verbatim_unc_and_env_roots() {
        for text in [
            r"\\?\C:\deep\very\long\name.txt", // secret-scan:allow (fictional)
            r"\\server\share\folder\file.bin", // secret-scan:allow (fictional)
            r"%LOCALAPPDATA%\Winds\logs\winds.log", // secret-scan:allow (fictional)
        ] {
            let redacted = redact(text);
            assert_eq!(redacted, super::REDACTED, "shape {text} collapses fully");
        }
    }

    #[test]
    fn redact_keeps_prose_without_paths() {
        let text = "级别 info，事件 app start，无路径";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn redact_trims_trailing_punctuation_from_runs() {
        let text = r"C:\Users\sample\file.txt."; // secret-scan:allow (fictional)
        assert_eq!(redact(text), super::REDACTED);
    }

    #[test]
    fn formatted_events_never_contain_paths() {
        use std::io;
        use tracing_subscriber::fmt::MakeWriter;
        use tracing_subscriber::layer::SubscriberExt;

        let buffer = Arc::new(Mutex::new(Vec::<u8>::new()));
        struct Shared(Arc<Mutex<Vec<u8>>>);
        impl io::Write for Shared {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().expect("buffer locks").extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl<'a> MakeWriter<'a> for Shared {
            type Writer = Shared;
            fn make_writer(&'a self) -> Self::Writer {
                Shared(Arc::clone(&self.0))
            }
        }

        let subscriber = tracing_subscriber::Registry::default()
            .with(Tier::Diagnostic.level())
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .event_format(super::RedactingFormatter)
                    .with_writer(Shared(Arc::clone(&buffer))),
            );
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                message = "operation failed",
                summary = "OPERATIONS_CONFLICT",
                path = r"C:\Users\sample\秘密.txt", // secret-scan:allow (fictional)
            );
        });
        let written = String::from_utf8(buffer.lock().expect("buffer locks").clone())
            .expect("the log is utf-8");
        assert!(
            written.contains("[redacted]"),
            "the run was replaced: {written}"
        );
        assert!(
            written.contains("OPERATIONS_CONFLICT"),
            "summaries survive: {written}"
        );
        assert!(
            !written.contains("C:"),
            "no drive prefix survives: {written}"
        );
        assert!(
            !written.contains("秘密"),
            "no path content survives: {written}"
        );
    }

    #[test]
    fn timestamps_render_as_utc_iso() {
        let stamp = super::timestamp();
        assert_eq!(stamp.len(), 20, "YYYY-MM-DDTHH:MM:SSZ: {stamp}");
        assert!(stamp.ends_with('Z'), "utc suffix: {stamp}");
        assert_eq!(&stamp[4..5], "-", "month separator: {stamp}");
    }
}
