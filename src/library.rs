use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use std::{fmt::Write, fs, path::Path};

const STYLE: &str = include_str!("library.css");

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn segment(name: &str) -> String {
    let mut result = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            let _ = write!(result, "%{byte:02X}");
        }
    }
    result
}

struct Entry {
    name: String,
    folder: bool,
    size: u64,
}

fn is_hidden(name: &str, metadata: &fs::Metadata) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

pub fn render(path: &Path, base: &Path, share: &str, table: bool) -> Response {
    let Ok(items) = fs::read_dir(path) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let mut entries = Vec::new();
    for item in items.flatten() {
        let Ok(meta) = fs::symlink_metadata(item.path()) else {
            continue;
        };
        if crate::server::is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            continue;
        }
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if is_hidden(&name, &meta) {
            continue;
        }
        entries.push(Entry {
            name,
            folder: meta.is_dir(),
            size: meta.len(),
        });
    }
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    let Ok(relative) = path.strip_prefix(base) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let mut url = format!("/{share}/");
    let mut crumbs =
        format!("<a href=\"/\">Chia sẻ</a><span>/</span><a href=\"{url}\">{share}</a>");
    let mut title = share.to_owned();
    let view_query = if table { "?view=table" } else { "" };
    for part in relative.iter() {
        let part = part.to_string_lossy();
        let _ = write!(url, "{}/", segment(&part));
        let label = escape(&part);
        let _ = write!(
            crumbs,
            "<span>/</span><a href=\"{url}{view_query}\">{label}</a>"
        );
        title = part.into_owned();
    }
    let title = escape(&title);
    let grid_selected = if table { "" } else { " aria-current=\"page\"" };
    let table_selected = if table { " aria-current=\"page\"" } else { "" };
    let total = entries.len();
    let mut html = format!(
        r#"<!doctype html><html lang="vi"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} · MiniWebDAV</title>
<style>{STYLE}</style></head><body><header><a href="/">MiniWebDAV</a><span>Thư viện tài liệu</span></header><main>
<nav aria-label="Vị trí">{crumbs}</nav><section class="toolbar"><div><h1>{title}</h1><p>{total} mục</p></div>
<div class="views" aria-label="Chế độ hiển thị"><a href="{url}"{grid_selected}>Lưới</a>
<a href="{url}?view=table"{table_selected}>Bảng</a></div></section>"#
    );
    if entries.is_empty() {
        html.push_str("<p class=\"empty\">Thư mục này chưa có tài liệu.</p>");
    } else {
        if table {
            html.push_str("<div class=\"table-wrap\"><table><thead><tr><th>Tên</th><th>Loại</th><th>Kích thước</th></tr></thead><tbody>");
        } else {
            html.push_str("<ul class=\"grid\">");
        }
        for entry in entries {
            let href = format!(
                "{url}{}{}",
                segment(&entry.name),
                if entry.folder {
                    if table { "/?view=table" } else { "/" }
                } else {
                    ""
                }
            );
            let kind = if entry.folder {
                "Thư mục".to_owned()
            } else {
                Path::new(&entry.name)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .filter(|ext| !ext.is_empty())
                    .map(|ext| ext.to_ascii_uppercase())
                    .unwrap_or_else(|| "Tệp".to_owned())
            };
            let name = escape(&entry.name);
            let kind = escape(&kind);
            let size = if entry.folder {
                "—".to_owned()
            } else {
                format_size(entry.size)
            };
            if table {
                let _ = write!(
                    html,
                    "<tr><td><a href=\"{href}\">{name}</a></td><td>{kind}</td><td>{size}</td></tr>"
                );
            } else {
                let icon = if entry.folder {
                    "<span class=\"shelf-icon folder-icon\" aria-hidden=\"true\"></span>".to_owned()
                } else {
                    format!("<span class=\"shelf-icon book-icon\"><span>{kind}</span></span>")
                };
                let detail = if entry.folder { &kind } else { &size };
                let _ = write!(
                    html,
                    "<li><a href=\"{href}\"><span class=\"shelf\">{icon}</span><strong>{name}</strong><small>{detail}</small></a></li>"
                );
            }
        }
        html.push_str(if table {
            "</tbody></table></div>"
        } else {
            "</ul>"
        });
    }
    html.push_str("</main></body></html>");
    ([
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'"),
        (header::CACHE_CONTROL, "private, no-store"),
    ], html).into_response()
}

fn format_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;
    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}
