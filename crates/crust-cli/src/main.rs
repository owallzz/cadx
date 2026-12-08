//! Command-line tool for inspecting, converting, auditing, and exporting DWG and DXF files.

use clap::{Parser, Subcommand, ValueEnum};
use crust::{
    detect_format, inspect_dwg_containers, read_file, to_geojson, to_svg, write_dwg_encrypted,
    write_file, CadVersion, FileFormat, ReadMode, ReadOptions, SvgOptions,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

#[derive(Parser)]
#[command(
    name = "crust",
    version,
    about = "Read, inspect, audit, convert, and export AutoCAD DWG and DXF files"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormatKind {
    Dwg,
    Dxf,
    DxfBin,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect header metadata, layers, blocks, entity counts, and bounding box
    Inspect {
        /// Input .dwg or .dxf file
        file: PathBuf,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Password for encrypted R2004+ DWG files
        #[arg(long)]
        password: Option<String>,
        /// Reject non-fatal CRC/recovery warnings
        #[arg(long)]
        strict: bool,
    },
    /// Convert between DWG and DXF (ASCII or Binary) across R12-R2018
    Convert {
        /// Input .dwg or .dxf file
        input: PathBuf,
        /// Output .dwg or .dxf file
        output: PathBuf,
        /// Target container format (inferred from output extension if omitted)
        #[arg(long, value_enum)]
        to: Option<OutputFormatKind>,
        /// Target AutoCAD version (e.g. R12, R14, R2000, R2004, R2007, R2010, R2013, R2018)
        #[arg(long, default_value = "R2018")]
        version: String,
        /// Encrypt output DWG with password (R2004+ DWG only)
        #[arg(long)]
        password: Option<String>,
        /// Password for reading an encrypted input DWG
        #[arg(long)]
        in_password: Option<String>,
        /// Reject non-fatal CRC/recovery warnings when reading input
        #[arg(long)]
        strict: bool,
    },
    /// Validate database integrity and optionally repair & save cleanly
    Audit {
        /// Input .dwg or .dxf file
        file: PathBuf,
        /// Repair broken references and normalize tables
        #[arg(long)]
        repair: bool,
        /// Write repaired drawing to output path (requires --repair)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Emit machine-readable JSON audit report
        #[arg(long)]
        json: bool,
        /// Password for encrypted DWG files
        #[arg(long)]
        password: Option<String>,
    },
    /// Export drawing model space to a standalone SVG file
    ExportSvg {
        /// Input .dwg or .dxf file
        input: PathBuf,
        /// Output .svg file (writes to stdout if omitted)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Use white background with dark stroke fallback for white/ACI-7 ink
        #[arg(long)]
        light: bool,
        /// SVG viewport width
        #[arg(long, default_value_t = 1024.0)]
        width: f64,
        /// SVG viewport height
        #[arg(long, default_value_t = 768.0)]
        height: f64,
        /// Password for encrypted DWG files
        #[arg(long)]
        password: Option<String>,
    },
    /// Export drawing geometry as GeoJSON FeatureCollection
    ExportGeojson {
        /// Input .dwg or .dxf file
        input: PathBuf,
        /// Output .geojson file (writes to stdout if omitted)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Password for encrypted DWG files
        #[arg(long)]
        password: Option<String>,
    },
    /// Dump raw DWG container structure, codepage, sections, and header diagnostics
    DumpDwg {
        /// Input .dwg file
        file: PathBuf,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
        /// Password for encrypted R2004+ DWG files
        #[arg(long)]
        password: Option<String>,
    },
}

#[derive(Serialize)]
struct InspectSummary {
    file: String,
    detected_format: String,
    version: String,
    codepage: String,
    entity_count: usize,
    model_space_count: usize,
    paper_space_count: usize,
    block_count: usize,
    layer_count: usize,
    object_count: usize,
    layers: Vec<String>,
    entity_types: BTreeMap<String, usize>,
    bounds: Option<[f64; 6]>,
    diagnostics: usize,
}

#[derive(Serialize)]
struct DwgDumpInfo {
    version: String,
    maintenance_version: u8,
    codepage: String,
    sections: Vec<DwgSectionEntry>,
    diagnostics: Vec<String>,
}

#[derive(Serialize)]
struct DwgSectionEntry {
    name: String,
    bytes: usize,
}

fn build_read_opts(password: Option<String>, strict: bool) -> ReadOptions {
    let mut opts = if strict {
        ReadOptions::strict()
    } else {
        ReadOptions::lenient()
    };
    opts.password = password;
    opts
}

fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("crust error: {err}");
        process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Commands::Inspect {
            file,
            json,
            password,
            strict,
        } => {
            let raw = fs::read(&file)?;
            let fmt = detect_format(&raw)?;
            let opts = build_read_opts(password, strict);
            let res = crust::read_bytes(&raw, &opts)?;
            let doc = &res.document;

            let mut entity_types: BTreeMap<String, usize> = BTreeMap::new();
            for e in doc.all_entities() {
                *entity_types.entry(e.type_name().to_string()).or_insert(0) += 1;
            }
            let bounds = doc.bounding_box().map(|b| {
                [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
            });

            let summary = InspectSummary {
                file: file.display().to_string(),
                detected_format: fmt.to_string(),
                version: doc.version().display_name().to_string(),
                codepage: format!("{:?}", doc.header.codepage),
                entity_count: doc.entity_count(),
                model_space_count: doc.model_space().len(),
                paper_space_count: doc.paper_space().len(),
                block_count: doc.blocks.len(),
                layer_count: doc.layers.len(),
                object_count: doc.object_count(),
                layers: doc.layers.iter().map(|l| l.name.clone()).collect(),
                entity_types,
                bounds,
                diagnostics: res.diagnostics.len(),
            };

            if json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!("File:          {}", summary.file);
                println!("Format:        {}", summary.detected_format);
                println!("CodePage:      {}", summary.codepage);
                println!(
                    "Entities:      {} (ModelSpace: {}, PaperSpace: {})",
                    summary.entity_count, summary.model_space_count, summary.paper_space_count
                );
                println!(
                    "Tables:        {} blocks, {} layers, {} objects",
                    summary.block_count, summary.layer_count, summary.object_count
                );
                if let Some(b) = summary.bounds {
                    println!(
                        "Bounds (WCS):  min=({:.3}, {:.3}, {:.3}) max=({:.3}, {:.3}, {:.3})",
                        b[0], b[1], b[2], b[3], b[4], b[5]
                    );
                }
                if !summary.entity_types.is_empty() {
                    println!("Entity counts: {:?}", summary.entity_types);
                }
                for d in &res.diagnostics {
                    println!("  [{:?}] {}: {}", d.severity, d.code, d.message);
                }
            }
        }
        Commands::Convert {
            input,
            output,
            to,
            version,
            password,
            in_password,
            strict,
        } => {
            let ver = CadVersion::from_code(&version)
                .ok_or_else(|| format!("unknown CAD version '{version}'"))?;
            let kind = to.unwrap_or_else(|| infer_output_format(&output));
            let target = match kind {
                OutputFormatKind::Dwg => FileFormat::Dwg(ver),
                OutputFormatKind::Dxf => FileFormat::DxfAscii(ver),
                OutputFormatKind::DxfBin => FileFormat::DxfBinary(ver),
            };
            let opts = build_read_opts(in_password, strict);
            let parsed = read_file(&input, &opts)?;
            if let Some(pw) = password {
                if !target.is_dwg() {
                    return Err("--password encryption is only supported for DWG outputs".into());
                }
                let bytes = write_dwg_encrypted(&parsed.document, ver, &pw)?;
                fs::write(&output, bytes)?;
            } else {
                write_file(&parsed.document, &output, target)?;
            }
            println!(
                "Converted {} -> {} ({})",
                input.display(),
                output.display(),
                target
            );
        }
        Commands::Audit {
            file,
            repair,
            out,
            json,
            password,
        } => {
            let raw = fs::read(&file)?;
            let src_fmt = detect_format(&raw)?;
            let mut opts = ReadOptions::lenient();
            opts.mode = ReadMode::Lenient;
            opts.password = password;
            let mut parsed = crust::read_bytes(&raw, &opts)?;
            let report = parsed.document.audit(repair);

            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Audit: {} error(s) found, {} repaired ({} diagnostic entries)",
                    report.errors_found,
                    report.errors_fixed,
                    report.diagnostics.len()
                );
                for d in &report.diagnostics {
                    println!("  [{:?}] {}: {}", d.severity, d.code, d.message);
                }
            }

            if let Some(out_path) = out {
                if !repair {
                    return Err("--out requires --repair to write the repaired drawing".into());
                }
                write_file(&parsed.document, &out_path, src_fmt)?;
                println!("Wrote repaired drawing to {}", out_path.display());
            }
        }
        Commands::ExportSvg {
            input,
            out,
            light,
            width,
            height,
            password,
        } => {
            let opts = build_read_opts(password, false);
            let parsed = read_file(&input, &opts)?;
            let mut svg_opts = if light {
                SvgOptions::light_background()
            } else {
                SvgOptions::default()
            };
            svg_opts.width = width;
            svg_opts.height = height;
            let svg = to_svg(&parsed.document, &svg_opts);
            write_or_print(out.as_deref(), &svg)?;
        }
        Commands::ExportGeojson {
            input,
            out,
            password,
        } => {
            let opts = build_read_opts(password, false);
            let parsed = read_file(&input, &opts)?;
            let geo = to_geojson(&parsed.document, &crust::TessellationOptions::default());
            write_or_print(out.as_deref(), &geo)?;
        }
        Commands::DumpDwg {
            file,
            json,
            password,
        } => {
            let raw = fs::read(&file)?;
            let opts = build_read_opts(password, false);
            let container = inspect_dwg_containers(&raw, &opts)?;
            let info = DwgDumpInfo {
                version: container.version.display_name().to_string(),
                maintenance_version: container.maintenance_version,
                codepage: format!("{:?}", container.codepage),
                sections: container
                    .sections
                    .iter()
                    .map(|(k, v)| DwgSectionEntry {
                        name: k.clone(),
                        bytes: v.len(),
                    })
                    .collect(),
                diagnostics: container
                    .diagnostics
                    .iter()
                    .map(|d| format!("[{:?}] {}: {}", d.severity, d.code, d.message))
                    .collect(),
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                println!("DWG Version:     {}", info.version);
                println!("Maintenance:     {}", info.maintenance_version);
                println!("CodePage:        {}", info.codepage);
                println!("Sections:");
                for s in &info.sections {
                    println!("  {:<24} {:>10} bytes", s.name, s.bytes);
                }
                for d in &info.diagnostics {
                    println!("  {d}");
                }
            }
        }
    }
    Ok(())
}

fn infer_output_format(path: &Path) -> OutputFormatKind {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("dwg") => OutputFormatKind::Dwg,
        _ => OutputFormatKind::Dxf,
    }
}

fn write_or_print(path: Option<&Path>, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(p) = path {
        fs::write(p, text)?;
    } else {
        println!("{text}");
    }
    Ok(())
}
