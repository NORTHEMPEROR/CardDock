use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use serde::Serialize;

use crate::models::{FileStatus, HashAlgorithm};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFileEntry {
    pub rel_path: String,
    pub size: u64,
    pub status: FileStatus,
    pub hash: Option<String>,
    pub error: Option<String>,
    pub verified_at_utc: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetReportContext {
    pub camera_brand: String,
    pub source_dir: String,
    pub target_dir: String,
    pub algorithm: HashAlgorithm,
    pub start_time_local: String,
    pub finish_time_local: String,
    pub start_time_utc: String,
    pub finish_time_utc: String,
    pub elapsed_secs: f64,
    pub avg_speed_mbps: f64,
    pub files: Vec<ReportFileEntry>,
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn pdf_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() && (c as u32) >= 32 && (c as u32) <= 126 => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

fn format_bytes_human(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < units.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx >= 2 {
        format!("{val:.2} {}", units[idx])
    } else {
        format!("{val:.0} {}", units[idx])
    }
}

fn mhl_hash_tag(alg: HashAlgorithm) -> &'static str {
    match alg {
        HashAlgorithm::Blake3 => "blake3",
        HashAlgorithm::XxHash64 => "xxhash64be",
        HashAlgorithm::Sha256 => "sha256",
    }
}

fn checksum_ext(alg: HashAlgorithm) -> &'static str {
    match alg {
        HashAlgorithm::Blake3 => "blake3",
        HashAlgorithm::XxHash64 => "xxhash64",
        HashAlgorithm::Sha256 => "sha256",
    }
}

fn write_mhl_1_1(path: &Path, ctx: &TargetReportContext) -> Result<(), String> {
    let tag = mhl_hash_tag(ctx.algorithm);
    let mut xml = String::with_capacity(4096);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<hashlist version=\"1.1\">\n");
    xml.push_str("  <creatorinfo>\n");
    xml.push_str("    <name>CardDock</name>\n");
    xml.push_str("    <version>1.0.0</version>\n");
    xml.push_str(&format!("    <startdate>{}</startdate>\n", xml_escape(&ctx.start_time_utc)));
    xml.push_str(&format!("    <finishdate>{}</finishdate>\n", xml_escape(&ctx.finish_time_utc)));
    xml.push_str("  </creatorinfo>\n");

    for entry in &ctx.files {
        if let Some(ref hash) = entry.hash {
            xml.push_str("  <hash>\n");
            xml.push_str(&format!("    <file>{}</file>\n", xml_escape(&entry.rel_path)));
            xml.push_str(&format!("    <size>{}</size>\n", entry.size));
            xml.push_str(&format!("    <{tag}>{}</{tag}>\n", xml_escape(hash)));
            xml.push_str(&format!("    <hashdate>{}</hashdate>\n", xml_escape(&entry.verified_at_utc)));
            xml.push_str("  </hash>\n");
        }
    }

    xml.push_str("</hashlist>\n");
    fs::write(path, xml).map_err(|e| format!("写入 MHL 报告失败: {e}"))
}

fn write_json_report(path: &Path, ctx: &TargetReportContext) -> Result<(), String> {
    let json = serde_json::to_string_pretty(ctx).map_err(|e| format!("序列化 JSON 报告失败: {e}"))?;
    fs::write(path, json).map_err(|e| format!("写入 JSON 报告失败: {e}"))
}

fn write_txt_report(path: &Path, ctx: &TargetReportContext) -> Result<(), String> {
    let verified = ctx.files.iter().filter(|f| f.status == FileStatus::Verified).count();
    let skipped = ctx.files.iter().filter(|f| f.status == FileStatus::Skipped).count();
    let failed = ctx.files.iter().filter(|f| f.status == FileStatus::Failed).count();
    let total_bytes: u64 = ctx.files.iter().map(|f| f.size).sum();

    let mut out = String::with_capacity(4096);
    out.push_str("========================================================================\n");
    out.push_str("  CardDock (影像归仓) v1.0 · 归仓回读校验凭证\n");
    out.push_str("========================================================================\n");
    out.push_str(&format!("开始时间   : {}\n", ctx.start_time_local));
    out.push_str(&format!("完成时间   : {}\n", ctx.finish_time_local));
    out.push_str(&format!("识别设备   : {}\n", ctx.camera_brand));
    out.push_str(&format!("源目录     : {}\n", ctx.source_dir));
    out.push_str(&format!("目标目录   : {}\n", ctx.target_dir));
    out.push_str(&format!("校验算法   : {}\n", ctx.algorithm.display_name()));
    out.push_str(&format!(
        "文件统计   : 总计 {} | 校验通过 {} | 已跳过 {} | 失败 {}\n",
        ctx.files.len(),
        verified,
        skipped,
        failed
    ));
    out.push_str(&format!(
        "数据与速率 : {} | 耗时 {:.2}s | 均速 {:.1} MB/s\n",
        format_bytes_human(total_bytes),
        ctx.elapsed_secs,
        ctx.avg_speed_mbps
    ));
    out.push_str("------------------------------------------------------------------------\n");
    out.push_str("状态       | 大小         | 哈希摘要                         | 相对路径\n");
    out.push_str("------------------------------------------------------------------------\n");

    for entry in &ctx.files {
        let status_label = match entry.status {
            FileStatus::Verified => "VERIFIED  ",
            FileStatus::Skipped => "SKIPPED   ",
            FileStatus::Failed => "FAILED    ",
            _ => "OTHER     ",
        };
        let hash_preview = entry
            .hash
            .as_deref()
            .map(|h| &h[..h.len().min(32)])
            .unwrap_or("-");
        out.push_str(&format!(
            "{} | {:>12} | {:<32} | {}\n",
            status_label,
            format_bytes_human(entry.size),
            hash_preview,
            entry.rel_path
        ));
    }

    fs::write(path, out).map_err(|e| format!("写入 TXT 报告失败: {e}"))
}

fn write_checksum_manifest(path: &Path, ctx: &TargetReportContext) -> Result<(), String> {
    let mut out = String::with_capacity(2048);
    for entry in &ctx.files {
        if let Some(ref hash) = entry.hash {
            out.push_str(&format!("{hash}  {}\n", entry.rel_path));
        }
    }
    fs::write(path, out).map_err(|e| format!("写入哈希清单失败: {e}"))
}

/// Generates a clean, multi-page A4 PDF 1.4 visual verification report using built-in
/// Type1 Helvetica / Courier fonts (zero external font dependencies across Windows & macOS).
fn write_paginated_pdf(path: &Path, ctx: &TargetReportContext) -> Result<(), String> {
    let verified = ctx.files.iter().filter(|f| f.status == FileStatus::Verified).count();
    let skipped = ctx.files.iter().filter(|f| f.status == FileStatus::Skipped).count();
    let failed = ctx.files.iter().filter(|f| f.status == FileStatus::Failed).count();
    let total_bytes: u64 = ctx.files.iter().map(|f| f.size).sum();
    let all_ok = failed == 0;

    // Build page content streams
    let mut page_streams: Vec<String> = Vec::new();
    let rows_first_page = 32usize;
    let rows_next_page = 46usize;

    let mut file_idx = 0usize;
    let total_rows = ctx.files.len();
    let total_pages = if total_rows <= rows_first_page {
        1
    } else {
        1 + (total_rows - rows_first_page).div_ceil(rows_next_page)
    };

    for page_num in 1..=total_pages {
        let mut s = String::with_capacity(4096);

        if page_num == 1 {
            // Dark header bar
            s.push_str("0.07 0.07 0.09 rg 0 772 595 70 re f\n");
            // Amber accent stripe
            s.push_str("0.96 0.62 0.04 rg 0 768 595 4 re f\n");
            // Title
            s.push_str("1 1 1 rg BT /F2 18 Tf 40 806 Td (CardDock v1.0 - Offload Verification Report) Tj ET\n");
            s.push_str(&format!(
                "0.78 0.78 0.82 rg BT /F1 9 Tf 40 786 Td (Generated: {}  |  Algorithm: {}) Tj ET\n",
                pdf_escape(&ctx.finish_time_local),
                pdf_escape(ctx.algorithm.display_name())
            ));

            // Verification status banner
            if all_ok {
                s.push_str("0.06 0.72 0.50 rg 425 790 130 26 re f\n");
                s.push_str("1 1 1 rg BT /F2 10 Tf 446 799 Td (ALL VERIFIED) Tj ET\n");
            } else {
                s.push_str("0.88 0.19 0.28 rg 415 790 140 26 re f\n");
                s.push_str("1 1 1 rg BT /F2 10 Tf 428 799 Td (ISSUES DETECTED) Tj ET\n");
            }

            // Summary card box
            s.push_str("0.96 0.96 0.97 rg 40 618 515 134 re f\n");
            s.push_str("0.82 0.82 0.85 RG 0.6 w 40 618 515 134 re S\n");

            let camera_ascii = match ctx.camera_brand.as_str() {
                s if s.contains("DJI") => "DJI",
                s if s.contains("Sony") => "Sony",
                s if s.contains("Canon") => "Canon",
                s if s.contains("GoPro") => "GoPro",
                s if s.contains("Insta360") => "Insta360",
                _ => "Generic Media",
            };

            let meta_lines = [
                format!("Device       : {camera_ascii}"),
                format!("Source Dir   : {}", truncate_str(&ctx.source_dir, 74)),
                format!("Target Dir   : {}", truncate_str(&ctx.target_dir, 74)),
                format!("Time Window  : {}  ->  {}", ctx.start_time_local, ctx.finish_time_local),
                format!(
                    "Files        : Total {}  |  Verified {}  |  Skipped {}  |  Failed {}",
                    ctx.files.len(),
                    verified,
                    skipped,
                    failed
                ),
                format!(
                    "Throughput   : {}  |  Elapsed {:.2}s  |  Avg Speed {:.1} MB/s",
                    format_bytes_human(total_bytes),
                    ctx.elapsed_secs,
                    ctx.avg_speed_mbps
                ),
            ];

            let mut y = 732;
            for line in &meta_lines {
                s.push_str(&format!(
                    "0.12 0.12 0.15 rg BT /F3 9 Tf 52 {y} Td ({}) Tj ET\n",
                    pdf_escape(line)
                ));
                y -= 18;
            }

            // Table header at y = 592
            draw_table_header(&mut s, 592);
            let mut row_y = 574;
            let limit = (file_idx + rows_first_page).min(total_rows);
            while file_idx < limit {
                draw_table_row(&mut s, row_y, &ctx.files[file_idx]);
                row_y -= 16;
                file_idx += 1;
            }
        } else {
            // Subsequent pages header
            s.push_str("0.12 0.12 0.15 rg BT /F2 11 Tf 40 808 Td (CardDock Verification Manifest (Continued)) Tj ET\n");
            s.push_str("0.82 0.82 0.85 RG 0.5 w 40 798 m 555 798 l S\n");

            draw_table_header(&mut s, 778);
            let mut row_y = 760;
            let limit = (file_idx + rows_next_page).min(total_rows);
            while file_idx < limit {
                draw_table_row(&mut s, row_y, &ctx.files[file_idx]);
                row_y -= 16;
                file_idx += 1;
            }
        }

        // Footer
        s.push_str("0.82 0.82 0.85 RG 0.5 w 40 42 m 555 42 l S\n");
        s.push_str(&format!(
            "0.45 0.45 0.50 rg BT /F1 8 Tf 40 28 Td (CardDock v1.0 - Readback Verified Offload Report) Tj ET\n"
        ));
        s.push_str(&format!(
            "0.45 0.45 0.50 rg BT /F1 8 Tf 490 28 Td (Page {} of {}) Tj ET\n",
            page_num, total_pages
        ));

        page_streams.push(s);
    }

    // Assemble PDF 1.4 objects
    // 1: Catalog, 2: Pages, 3: Helvetica, 4: Helvetica-Bold, 5: Courier
    // Then for each page i: (6 + 2*i) = Page object, (7 + 2*i) = Content stream
    let mut objects: Vec<String> = Vec::new();
    let page_ids: Vec<usize> = (0..page_streams.len()).map(|i| 6 + i * 2).collect();
    let kids_str = page_ids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");

    objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_string());
    objects.push(format!(
        "<< /Type /Pages /Kids [ {kids_str} ] /Count {} >>",
        page_ids.len()
    ));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string());
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_string());
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_string());

    for (i, stream) in page_streams.iter().enumerate() {
        let content_id = 7 + i * 2;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >> /Contents {content_id} 0 R >>"
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}endstream",
            stream.len(),
            stream
        ));
    }

    let mut file = File::create(path).map_err(|e| format!("创建 PDF 报告失败: {e}"))?;
    file.write_all(b"%PDF-1.4\n").map_err(|e| e.to_string())?;

    let mut offsets: Vec<usize> = Vec::with_capacity(objects.len() + 1);
    offsets.push(0);
    let mut pos: usize = 9;

    for (idx, body) in objects.iter().enumerate() {
        offsets.push(pos);
        let entry = format!("{} 0 obj\n{}\nendobj\n", idx + 1, body);
        file.write_all(entry.as_bytes()).map_err(|e| e.to_string())?;
        pos += entry.len();
    }

    let xref_pos = pos;
    let xref_header = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    file.write_all(xref_header.as_bytes()).map_err(|e| e.to_string())?;

    for offset in offsets.iter().skip(1) {
        let line = format!("{offset:010} 00000 n \n");
        file.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        objects.len() + 1,
        xref_pos
    );
    file.write_all(trailer.as_bytes()).map_err(|e| e.to_string())?;
    Ok(())
}

fn draw_table_header(s: &mut String, y: i32) {
    s.push_str(&format!("0.15 0.15 0.18 rg 40 {} 515 16 re f\n", y - 4));
    s.push_str(&format!(
        "1 1 1 rg BT /F2 8 Tf 46 {y} Td (STATUS) Tj 105 0 Td (SIZE) Tj 72 0 Td (HASH DIGEST) Tj 160 0 Td (RELATIVE PATH) Tj ET\n"
    ));
}

fn draw_table_row(s: &mut String, y: i32, entry: &ReportFileEntry) {
    let (status_str, r, g, b) = match entry.status {
        FileStatus::Verified => ("VERIFIED", 0.05, 0.55, 0.35),
        FileStatus::Skipped => ("SKIPPED", 0.40, 0.40, 0.45),
        FileStatus::Failed => ("FAILED", 0.80, 0.15, 0.22),
        _ => ("OTHER", 0.40, 0.40, 0.45),
    };
    let size_str = format_bytes_human(entry.size);
    let hash_str = entry
        .hash
        .as_deref()
        .map(|h| truncate_str(h, 24))
        .unwrap_or_else(|| "-".to_string());
    let path_str = truncate_str(&entry.rel_path, 38);

    s.push_str(&format!(
        "{r:.2} {g:.2} {b:.2} rg BT /F2 8 Tf 46 {y} Td ({status_str}) Tj ET\n"
    ));
    s.push_str(&format!(
        "0.18 0.18 0.22 rg BT /F3 8 Tf 151 {y} Td ({}) Tj 72 0 Td ({}) Tj 160 0 Td ({}) Tj ET\n",
        pdf_escape(&size_str),
        pdf_escape(&hash_str),
        pdf_escape(&path_str)
    ));
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else if max_chars > 3 {
        let tail: String = s.chars().skip(count - (max_chars - 3)).collect();
        format!("...{tail}")
    } else {
        s.chars().take(max_chars).collect()
    }
}

/// Generates MHL 1.1, Paginated PDF, JSON, TXT, and standard checksum manifest inside
/// `<target_root>/CardDock_Reports/`.
pub fn generate_reports_for_target(
    target_root: &Path,
    ctx: &TargetReportContext,
    timestamp_slug: &str,
) -> Result<PathBuf, String> {
    let report_dir = target_root.join("CardDock_Reports");
    fs::create_dir_all(&report_dir)
        .map_err(|e| format!("创建报告目录失败 ({}): {e}", report_dir.display()))?;

    let mhl_path = report_dir.join(format!("CardDock_{timestamp_slug}.mhl"));
    let pdf_path = report_dir.join(format!("CardDock_{timestamp_slug}.pdf"));
    let json_path = report_dir.join("report.json");
    let txt_path = report_dir.join("report.txt");
    let checksum_path = report_dir.join(format!(
        "checksums_{timestamp_slug}.{}",
        checksum_ext(ctx.algorithm)
    ));

    write_mhl_1_1(&mhl_path, ctx)?;
    write_paginated_pdf(&pdf_path, ctx)?;
    write_json_report(&json_path, ctx)?;
    write_txt_report(&txt_path, ctx)?;
    write_checksum_manifest(&checksum_path, ctx)?;

    Ok(report_dir)
}

pub fn now_timestamps() -> (String, String, String) {
    let local: DateTime<Local> = Local::now();
    let utc: DateTime<Utc> = Utc::now();
    (
        local.format("%Y-%m-%d %H:%M:%S").to_string(),
        utc.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        local.format("%Y%m%d_%H%M%S").to_string(),
    )
}
