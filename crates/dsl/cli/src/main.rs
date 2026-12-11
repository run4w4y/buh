//! Standalone formatter, diagnostic checker, and stdio LSP server for `.buh`
//! routing rule DSL files.

mod fs_resolver;
mod lsp;

#[cfg(test)]
mod test;

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use dsl_ide::{DiagnosticSeverity, DocumentKind, IdeContext, analyze_code, format_cst};
use dsl_lower::{ParsedDocument, parse_auto_document};
use rules_opt::CanonicalId;

use crate::fs_resolver::FsResolver;

#[derive(Debug, Parser)]
#[command(
    name = "buh-dsl",
    about = "Formatter, checker, and LSP server for buh routing rule DSL"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Format `.buh` rule files (in place by default, or `--check` / `--stdin`).
    Fmt {
        /// Exit non-zero if any file is not formatted instead of writing changes.
        #[arg(long)]
        check: bool,

        /// Read source from stdin and write formatted text to stdout.
        #[arg(long)]
        stdin: bool,

        /// Files or directories containing `.buh` files.
        paths: Vec<PathBuf>,
    },

    /// Check `.buh` rule files for syntax and semantic diagnostics.
    Check {
        /// Optional known rule-set names used for `rule-set:` reference warnings.
        #[arg(long, value_delimiter = ',')]
        rule_sets: Vec<String>,

        /// Files or directories containing `.buh` files.
        paths: Vec<PathBuf>,
    },

    /// Start the Language Server Protocol server over stdio.
    Lsp {
        /// Optional known rule-set names used for `rule-set:` warnings and completions.
        #[arg(long, value_delimiter = ',')]
        rule_sets: Vec<String>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(cli).await {
        Ok(ok) if ok => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<bool> {
    match cli.command {
        Command::Fmt {
            check,
            stdin,
            paths,
        } => run_fmt(check, stdin, &paths),
        Command::Check { rule_sets, paths } => run_check(&rule_sets, &paths),
        Command::Lsp { rule_sets } => {
            lsp::serve(rule_sets).await;
            Ok(true)
        }
    }
}

fn format_document(source: &str) -> String {
    let code = analyze_code(source, &IdeContext::default());
    let Some(root) = code.cst.root() else {
        return source.to_owned();
    };

    let mut formatted = format_cst(source, root);

    if !formatted.is_empty() && !formatted.ends_with('\n') {
        formatted.push('\n');
    }

    formatted
}

fn run_fmt(check: bool, stdin: bool, paths: &[PathBuf]) -> Result<bool> {
    if stdin {
        let mut input = String::new();
        io::stdin()
            .read_to_string(&mut input)
            .context("failed to read stdin")?;

        let formatted = format_document(&input);

        if check {
            return Ok(formatted == input);
        }

        io::stdout()
            .write_all(formatted.as_bytes())
            .context("failed to write stdout")?;
        return Ok(true);
    }

    let files = collect_buh_files(paths)?;
    let mut dirty = false;

    for path in files {
        let source = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let formatted = format_document(&source);

        if formatted == source {
            continue;
        }

        if check {
            eprintln!("would reformat {}", path.display());
            dirty = true;
        } else {
            fs::write(&path, formatted)
                .with_context(|| format!("failed to write {}", path.display()))?;
        }
    }

    Ok(!dirty)
}

fn run_check(rule_sets: &[String], paths: &[PathBuf]) -> Result<bool> {
    let files = collect_buh_files(paths)?;
    let resolver = FsResolver::from_files(&files, rule_sets);
    let mut has_errors = false;

    for path in files {
        let source = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let kind = match parse_auto_document(&source) {
            Ok(ParsedDocument::RuleSet(_)) => DocumentKind::RuleSet,
            _ => DocumentKind::Bundle,
        };
        let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let root_id = CanonicalId(canonical.to_string_lossy().into_owned());
        let ctx = IdeContext {
            kind,
            resolver: &resolver,
            from: Some(&root_id),
            target_capabilities: None,
        };
        let code = analyze_code(&source, &ctx);

        for diag in &code.analysis.diagnostics {
            let level = match diag.severity {
                DiagnosticSeverity::Error => {
                    has_errors = true;
                    "error"
                }
                DiagnosticSeverity::Warning => "warning",
            };

            eprintln!(
                "{}:{}:{}: {level}: {}",
                path.display(),
                diag.line,
                diag.col_start,
                diag.message
            );

            if let Some(help) = &diag.help {
                eprintln!("  help: {help}");
            }
        }
    }

    Ok(!has_errors)
}

fn collect_buh_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();

    for path in paths {
        collect_path(path, &mut out)?;
    }

    out.sort();
    out.dedup();

    Ok(out)
}

fn collect_path(path: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let meta = fs::metadata(path).with_context(|| format!("cannot stat {}", path.display()))?;

    if meta.is_file() {
        out.push(path.to_path_buf());
        return Ok(());
    }

    if !meta.is_dir() {
        return Ok(());
    }

    for entry in fs::read_dir(path).with_context(|| format!("cannot read {}", path.display()))? {
        let entry = entry?;
        let child = entry.path();

        if child.is_dir() {
            collect_path(&child, out)?;
        } else if child.extension().and_then(|ext| ext.to_str()) == Some("buh") {
            out.push(child);
        }
    }

    Ok(())
}
