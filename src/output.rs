//! Functions for printing pages to the terminal

use std::io::{self, BufRead, BufReader, Read, Write};

use anyhow::{Context, Result};
use log::warn;
use yansi::Paint;

use crate::{
    config::{Config, PlaceholderFormat, StyleConfig},
    formatter::{PageSnippet, highlight_lines},
    types::LineType,
};

/// Set up display pager
///
/// SAFETY: this function may be called multiple times
#[cfg(not(target_os = "windows"))]
fn configure_pager(_: bool) {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| pager::Pager::with_default_pager("less -R").setup());
}

#[cfg(target_os = "windows")]
fn configure_pager(enable_styles: bool) {
    use crate::utils::print_warning;
    print_warning(enable_styles, "--pager flag not available on Windows!");
}

/// Print page by path
pub fn print_page(
    reader: impl Read,
    enable_markdown: bool,
    enable_styles: bool,
    use_pager: bool,
    config: &Config,
) -> Result<()> {
    let reader = BufReader::new(reader);

    // Configure pager if applicable
    if use_pager || config.display.use_pager {
        configure_pager(enable_styles);
    }

    // Lock stdout only once, this improves performance considerably
    let stdout = io::stdout();
    let mut handle = stdout.lock();

    if enable_markdown {
        // Print the raw markdown of the file.
        for line in reader.lines() {
            let line = line.context("Error while reading from a page")?;
            writeln!(handle, "{line}").context("Could not write to stdout")?;
        }
    } else {
        // Closure that processes a page snippet and writes it to stdout
        let mut process_snippet = |snip: PageSnippet<&str>| {
            if snip.is_empty() {
                Ok(())
            } else {
                print_snippet(
                    &mut handle,
                    snip,
                    &config.style,
                    config.display.placeholder_format,
                )
                .context("Failed to print snippet")
            }
        };

        let line_iterator = reader.lines().flat_map(|line_result| match line_result {
            Ok(line) => Some(LineType::from(line.as_str())),
            Err(e) => {
                warn!("Could not read line from reader: {e:?}");
                None
            }
        });

        highlight_lines(
            line_iterator,
            &mut process_snippet,
            !config.display.compact,
            config.display.show_title,
            config.display.indent,
        )
        .context("Could not write to stdout")?;
    }

    // We're done outputting data, flush stdout now!
    handle.flush().context("Could not flush stdout")?;

    Ok(())
}

fn print_snippet(
    writer: &mut impl Write,
    snip: PageSnippet<&str>,
    style: &StyleConfig,
    placeholder_format: PlaceholderFormat,
) -> io::Result<()> {
    use PageSnippet::*;

    match snip {
        CommandName(s) | Title(s) => {
            write!(writer, "{}", sanitize(s).paint(style.command_name))
        }
        Placeholder(s) => write!(writer, "{}", sanitize(s).paint(style.example_variable)),
        PlaceholderVariants { short, long } => {
            let short = sanitize(short);
            let long = sanitize(long);
            match placeholder_format {
                PlaceholderFormat::Short => write!(writer, "{}", short.paint(style.example_code)),
                PlaceholderFormat::Long => write!(writer, "{}", long.paint(style.example_code)),
                PlaceholderFormat::Both => {
                    write!(
                        writer,
                        "{}",
                        format!("[{short}|{long}]").paint(style.example_code)
                    )
                }
            }
        }
        NormalCode(s) => write!(writer, "{}", sanitize(s).paint(style.example_code)),
        Description(s) => write!(writer, "{}", sanitize(s).paint(style.description)),
        Text(s) => write!(writer, "{}", sanitize(s).paint(style.example_text)),
        Indent(n) => write!(writer, "{:n$}", ' '),
        Linebreak => writeln!(writer),
    }
}

/// Strip ASCII control characters (including the ESC that starts a terminal
/// escape sequence) from tldr-page content before it reaches the terminal.
/// A compromised page or mirror could otherwise embed a sequence that does
/// more than just color text, e.g. hiding/rewriting what's displayed or
/// (on some terminals) triggering OSC-based side effects.
///
/// Returns a borrowed `Cow` in the common case where nothing needed removing.
fn sanitize(s: &str) -> std::borrow::Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_control()) {
        s.chars().filter(|c| !c.is_ascii_control()).collect()
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize;

    #[test]
    fn sanitize_leaves_plain_text_untouched() {
        assert_eq!(
            sanitize("tar -xzf {{archive.tar.gz}}"),
            "tar -xzf {{archive.tar.gz}}"
        );
    }

    #[test]
    fn sanitize_strips_escape_sequences() {
        // The ESC byte that starts an ANSI/OSC escape sequence is removed;
        // the rest of the (otherwise printable) sequence is left as text,
        // so it can no longer be interpreted as a control sequence.
        let malicious = "safe\x1b[31mred\x1b[0mtext";
        assert_eq!(sanitize(malicious), "safe[31mred[0mtext");
        assert!(!sanitize(malicious).contains('\x1b'));
    }

    #[test]
    fn sanitize_strips_other_control_characters() {
        assert_eq!(sanitize("a\x07b\x1bc\x7fd"), "abcd");
    }

    #[test]
    fn sanitize_keeps_borrowed_when_unchanged() {
        assert!(matches!(
            sanitize("no control chars here"),
            std::borrow::Cow::Borrowed(_)
        ));
    }
}
