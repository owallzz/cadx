//! Command-line tool for inspecting, converting, auditing, and exporting DWG and DXF files.

use clap::{Parser, Subcommand, ValueEnum};
use crust::{
    detect_format, inspect_dwg_containers, list_layouts, plot_document, plot_pages_to_png,
    plot_pages_to_svg, read_file, to_geojson, to_svg, write_dwg_encrypted, write_file,
    CadVersion, FileFormat, Margins, Orientation, PaperSize, PlotArea, PlotOptions,
    PlotOutputFormat, PlotScale, PlotStyleTable, PlotTarget, Point2, ReadMode, ReadOptions,
    SvgOptions,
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
#[allow(clippy::large_enum_variant)]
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
    /// Plot Model Space or Paper Space layouts to PDF, PNG, SVG, or HP-GL/2
    Plot {
        /// Input .dwg or .dxf file
        input: PathBuf,
        /// Output file path (e.g. sheet.pdf, sheet.png, sheet.svg, sheet.plt)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Output format: pdf, png, svg, hpgl2 (inferred from output extension if omitted)
        #[arg(long)]
        format: Option<String>,
        /// Paper size (e.g. A4, A3, A1, "ANSI D", "ARCH E", 297x210, 11x8.5in)
        #[arg(long, default_value = "A4")]
        paper: String,
        /// Sheet orientation: auto, portrait, or landscape
        #[arg(long, default_value = "auto")]
        orientation: String,
        /// Margins in mm (single value like 10 or top,right,bottom,left)
        #[arg(long, default_value = "10")]
        margins: String,
        /// Paper Space layout name to plot (or "active")
        #[arg(long, conflicts_with_all = ["model", "all_layouts"])]
        layout: Option<String>,
        /// Force plotting Model Space
        #[arg(long)]
        model: bool,
        /// Plot all layouts (multi-page PDF/HP-GL/2, or <stem>_<layout>.<ext> for PNG/SVG)
        #[arg(long)]
        all_layouts: bool,
        /// Scale specification: fit, 1:100, 1:50, 2:1, or decimal factor
        #[arg(long, default_value = "fit")]
        scale: String,
        /// Plot area: extents, limits, or layout
        #[arg(long, default_value = "extents")]
        area: String,
        /// Explicit rectangular plot window x1,y1,x2,y2 in drawing units
        #[arg(long)]
        window: Option<String>,
        /// Plot style preset (acad, monochrome, grayscale, screen50) or .ctb/.stb path
        #[arg(long)]
        ctb: Option<String>,
        /// PNG resolution in DPI
        #[arg(long, default_value_t = 300)]
        dpi: u32,
        /// Sheet background hex color (#RRGGBB or #RRGGBBAA)
        #[arg(long, default_value = "#FFFFFF")]
        background: String,
        /// Disable object lineweights (use uniform default pen width)
        #[arg(long)]
        no_lineweights: bool,
        /// Disable entity/layer transparency when plotting
        #[arg(long)]
        no_transparency: bool,
        /// Do not center plot in printable sheet area
        #[arg(long)]
        no_center: bool,
        /// Rotate output 180 degrees
        #[arg(long)]
        upside_down: bool,
        /// List available layouts in the drawing instead of plotting
        #[arg(long)]
        list_layouts: bool,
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
        Commands::Plot {
            input,
            output,
            format,
            paper,
            orientation,
            margins,
            layout,
            model,
            all_layouts,
            scale,
            area,
            window,
            ctb,
            dpi,
            background,
            no_lineweights,
            no_transparency,
            no_center,
            upside_down,
            list_layouts: show_layouts,
            password,
        } => {
            let read_opts = build_read_opts(password, false);
            let parsed = read_file(&input, &read_opts)?;
            let doc = &parsed.document;

            if show_layouts {
                let layouts = list_layouts(doc);
                for lay in layouts {
                    println!(
                        "{} (tab {}, paper {:.1}x{:.1}mm{})",
                        lay.name,
                        lay.tab_order,
                        lay.paper_width_mm,
                        lay.paper_height_mm,
                        if lay.is_model_space { ", model" } else { "" }
                    );
                }
                return Ok(());
            }

            let out_path = output.ok_or("--output (-o) is required unless --list-layouts is set")?;
            let resolved_format = if let Some(ref fmt) = format {
                PlotOutputFormat::from_str_name(fmt)?
            } else {
                infer_plot_format(&out_path)
            };

            let mut opts = PlotOptions {
                format: resolved_format,
                paper: PaperSize::from_name(&paper)?,
                orientation: Orientation::from_str_name(&orientation)?,
                margins: parse_margins_arg(&margins)?,
                scale: PlotScale::from_str_spec(&scale)?,
                center_plot: !no_center,
                dpi,
                background: crust::plot::parse_hex_color(&background)?,
                plot_lineweights: !no_lineweights,
                plot_transparency: !no_transparency,
                plot_upside_down: upside_down,
                ..Default::default()
            };

            opts.target = if all_layouts {
                PlotTarget::AllLayouts
            } else if model {
                PlotTarget::ModelSpace
            } else if let Some(lay) = layout {
                if lay.eq_ignore_ascii_case("active") {
                    PlotTarget::ActiveLayout
                } else {
                    PlotTarget::Layout(lay)
                }
            } else {
                PlotTarget::ModelSpace
            };

            if let Some(win) = window {
                opts.area = parse_window_arg(&win)?;
            } else {
                opts.area = match area.trim().to_ascii_lowercase().as_str() {
                    "extents" => PlotArea::Extents,
                    "limits" => PlotArea::Limits,
                    "layout" => PlotArea::Layout,
                    _ => {
                        return Err(
                            format!("invalid plot area '{area}' (expected extents, limits, or layout)")
                                .into(),
                        )
                    }
                };
            }

            if let Some(ctb_arg) = ctb {
                let candidate = Path::new(&ctb_arg);
                if candidate.is_file() {
                    let ctb_bytes = fs::read(candidate)?;
                    opts.plot_style_table = Some(PlotStyleTable::from_bytes(&ctb_bytes)?);
                } else {
                    opts.plot_style_preset = Some(ctb_arg);
                }
            }

            if let Some(parent) = out_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }

            if all_layouts && matches!(opts.format, PlotOutputFormat::Png | PlotOutputFormat::Svg) {
                let pages = match opts.format {
                    PlotOutputFormat::Png => plot_pages_to_png(doc, &opts)?,
                    PlotOutputFormat::Svg => plot_pages_to_svg(doc, &opts)?,
                    _ => unreachable!(),
                };
                if pages.len() == 1 {
                    fs::write(&out_path, &pages[0].1)?;
                    println!("Plotted {} bytes -> {}", pages[0].1.len(), out_path.display());
                } else {
                    let parent = out_path.parent().unwrap_or_else(|| Path::new(""));
                    let stem = out_path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("plot");
                    let ext = opts.format.extension();
                    for (idx, (lay_name, bytes)) in pages.iter().enumerate() {
                        let clean = sanitize_filename(lay_name);
                        let page_path = parent.join(format!("{stem}_{idx}_{clean}.{ext}"));
                        fs::write(&page_path, bytes)?;
                        println!(
                            "Plotted layout '{}' ({} bytes) -> {}",
                            lay_name,
                            bytes.len(),
                            page_path.display()
                        );
                    }
                }
            } else {
                let bytes = plot_document(doc, &opts)?;
                fs::write(&out_path, &bytes)?;
                println!("Plotted {} bytes -> {}", bytes.len(), out_path.display());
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

fn infer_plot_format(path: &Path) -> PlotOutputFormat {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => PlotOutputFormat::Png,
        Some("svg") => PlotOutputFormat::Svg,
        Some("plt" | "hpgl" | "hpgl2" | "hpg") => PlotOutputFormat::Hpgl2,
        _ => PlotOutputFormat::Pdf,
    }
}

fn parse_margins_arg(s: &str) -> Result<Margins, Box<dyn std::error::Error>> {
    let parts: Vec<&str> = s.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    match parts.len() {
        1 => {
            let v: f64 = parts[0].parse()?;
            if !v.is_finite() || v < 0.0 {
                return Err("margin must be finite and non-negative".into());
            }
            Ok(Margins::uniform(v))
        }
        4 => {
            let vals: Result<Vec<f64>, _> = parts.iter().map(|p| p.parse::<f64>()).collect();
            let vals = vals?;
            if vals.iter().any(|v| !v.is_finite() || *v < 0.0) {
                return Err("margins must be finite and non-negative".into());
            }
            Ok(Margins {
                top_mm: vals[0],
                right_mm: vals[1],
                bottom_mm: vals[2],
                left_mm: vals[3],
            })
        }
        _ => Err(format!("invalid margins '{s}' (expected <mm> or <top,right,bottom,left>)").into()),
    }
}

fn parse_window_arg(s: &str) -> Result<PlotArea, Box<dyn std::error::Error>> {
    let parts: Vec<&str> = s.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() != 4 {
        return Err(format!("invalid window '{s}' (expected x1,y1,x2,y2)").into());
    }
    let x1: f64 = parts[0].parse()?;
    let y1: f64 = parts[1].parse()?;
    let x2: f64 = parts[2].parse()?;
    let y2: f64 = parts[3].parse()?;
    Ok(PlotArea::Window {
        min: Point2::new(x1.min(x2), y1.min(y2)),
        max: Point2::new(x1.max(x2), y1.max(y2)),
    })
}

fn sanitize_filename(name: &str) -> String {
    let out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "layout".to_string()
    } else {
        out
    }
}
