//! A PDF read for the model: the text of a range of its pages and, for a caller whose model
//! reads documents, those pages cut into a PDF of their own.

use std::time::{Duration, Instant};

use super::images::{read_slot, too_large, MAX_IMAGE_BYTES, MAX_SOURCE_BYTES};
use super::Ctx;

/// The most pages one call reads.
pub(super) const MAX_PAGES: u32 = 20;
/// A parse running in a blocking thread cannot be cancelled: it stops reading pages past
/// this, and the call stops waiting for it a little later.
const PARSE_DEADLINE: Duration = Duration::from_secs(10);
const PARSE_WAIT: Duration = Duration::from_secs(15);

/// The pages asked for, 1-based; `last` is `None` for "to the end".
#[derive(Debug, PartialEq)]
pub(super) struct Pages {
    pub first: u32,
    pub last: Option<u32>,
}

/// `"3"`, `"3-7"` or `"3-"`; the first pages when absent.
pub(super) fn parse_pages(arg: Option<&str>) -> Result<Pages, String> {
    let Some(arg) = arg.map(str::trim).filter(|a| !a.is_empty()) else {
        return Ok(Pages { first: 1, last: None });
    };
    let bad = || {
        format!(
            "`pages` must be a page or a range such as \"3\", \"3-7\" or \"3-\", not \"{arg}\"."
        )
    };
    let page = |s: &str| {
        s.trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n >= 1)
            .ok_or_else(bad)
    };
    match arg.split_once('-') {
        None => page(arg).map(|n| Pages { first: n, last: Some(n) }),
        Some((first, "")) => Ok(Pages { first: page(first)?, last: None }),
        Some((first, last)) => {
            let (first, last) = (page(first)?, page(last)?);
            if last < first {
                return Err(bad());
            }
            Ok(Pages { first, last: Some(last) })
        }
    }
}

/// The pages read.
#[derive(Debug)]
pub(super) struct PdfPages {
    pub page_count: u32,
    pub first: u32,
    /// The last page whose text is shown, the first one included when it is cut.
    pub last: u32,
    /// Each page shown under a `--- page N ---` line; empty when none has text.
    pub text: String,
    pub notes: Vec<String>,
    /// The pages shown as a PDF, or why they are not: only when it was asked for.
    pub document: Option<Result<Vec<u8>, String>>,
}

#[derive(Debug)]
pub(super) enum Unread {
    /// A call the model has to change, such as a page past the end.
    Refused(String),
    /// A file that cannot be read: what the model reads, and the `feature_usage` key.
    Skipped { key: &'static str, why: String },
}

fn skipped(key: &'static str, why: impl Into<String>) -> Unread {
    Unread::Skipped { key, why: why.into() }
}

/// Download the file and read `pages` of it, whose text takes at most `budget` bytes once
/// escaped in the result.
pub(super) async fn read_pdf(
    ctx: &Ctx<'_>,
    download: &str,
    pages: Pages,
    budget: usize,
    document: bool,
) -> Result<PdfPages, Unread> {
    if !cfg!(all(feature = "private", feature = "parquet")) {
        return Err(skipped(
            "unavailable",
            "reading object storage needs Windmill Enterprise Edition",
        ));
    }
    let slot = read_slot()
        .await
        .map_err(|busy| skipped(busy.key, busy.why))?;
    let bytes = match ctx.get_bytes(download, MAX_SOURCE_BYTES).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(skipped("too_large", too_large().why)),
        Err(error) => return Err(Unread::Refused(error)),
    };
    let deadline = Instant::now() + PARSE_DEADLINE;
    let parse = tokio::task::spawn_blocking(move || {
        // Held until the parse ends, also when the answer is no longer awaited.
        let _slot = slot;
        read_pages(&bytes, &pages, budget, document, deadline)
    });
    match tokio::time::timeout(PARSE_WAIT, parse).await {
        Ok(Ok(read)) => read,
        Ok(Err(_)) => Err(skipped(
            "malformed",
            "the file is not a readable PDF (its parser failed)",
        )),
        Err(_) => Err(skipped("timeout", "the PDF takes too long to parse")),
    }
}

#[cfg(feature = "parquet")]
fn read_pages(
    bytes: &[u8],
    pages: &Pages,
    budget: usize,
    document: bool,
    deadline: Instant,
) -> Result<PdfPages, Unread> {
    use super::storage::{cut_escaped, escaped_len};
    // An owner password only restricts printing or copying: the load opens such a file.
    let doc = lopdf::Document::load_mem(bytes).map_err(|error| {
        let error: String = error.to_string().chars().take(200).collect();
        skipped(
            "malformed",
            format!("the file is not a readable PDF ({error})"),
        )
    })?;
    if doc.is_encrypted() {
        return Err(skipped("encrypted", "the PDF is encrypted with a password"));
    }
    let page_count = doc.get_pages().len() as u32;
    if page_count == 0 {
        return Err(skipped("malformed", "the PDF has no pages"));
    }
    let first = pages.first;
    if first > page_count {
        return Err(Unread::Refused(format!(
            "This PDF has {page_count} pages: `pages` must be within 1-{page_count}."
        )));
    }
    let asked = pages.last.unwrap_or(page_count).min(page_count);
    let end = asked.min(first + MAX_PAGES - 1);
    let mut notes = vec![];
    if pages.last.is_some() && asked > end {
        notes.push(format!("At most {MAX_PAGES} pages are read per call."));
    }

    let mut text = String::new();
    let mut used = 0;
    let mut last = first;
    let mut has_text = false;
    for n in first..=end {
        if n > first && Instant::now() > deadline {
            notes.push(format!(
                "Reading stopped before page {n}: the PDF takes too long to parse."
            ));
            break;
        }
        // A page whose content cannot be decoded reads as a page without text.
        let page = doc.extract_text(&[n]).unwrap_or_default();
        has_text |= !page.trim().is_empty();
        let page = format!("--- page {n} ---\n{}\n", page.trim());
        let cost = escaped_len(&page);
        if used + cost > budget {
            if n == first {
                let shown = cut_escaped(&page, budget);
                text.push_str(shown);
                notes.push(format!(
                    "Page {n} is cut: only its first {} characters fit.",
                    shown.chars().count()
                ));
            }
            break;
        }
        used += cost;
        text.push_str(&page);
        last = n;
    }
    if !has_text {
        text.clear();
        notes.push(format!(
            "{} no text layer: the PDF is likely a scan.",
            match first == last {
                true => format!("Page {first} has"),
                false => format!("Pages {first}-{last} have"),
            }
        ));
    }
    let document = document.then(|| cut(doc, first, last));
    Ok(PdfPages { page_count, first, last, text, notes, document })
}

#[cfg(not(feature = "parquet"))]
fn read_pages(
    _bytes: &[u8],
    _pages: &Pages,
    _budget: usize,
    _document: bool,
    _deadline: Instant,
) -> Result<PdfPages, Unread> {
    Err(skipped(
        "unavailable",
        "this server is built without object storage",
    ))
}

/// Pages `first` to `last` as a PDF of their own, within the size a model takes.
#[cfg(feature = "parquet")]
fn cut(mut doc: lopdf::Document, first: u32, last: u32) -> Result<Vec<u8>, String> {
    let others: Vec<u32> = doc
        .get_pages()
        .into_keys()
        .filter(|n| *n < first || *n > last)
        .collect();
    doc.delete_pages(&others);
    doc.prune_objects();
    doc.compress();
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf)
        .map_err(|error| format!("the pages cannot be written as a PDF: {error}"))?;
    if pdf.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "the pages shown make a {:.1} MB PDF, over the {:.2} MB a model takes{}",
            pdf.len() as f64 / 1e6,
            MAX_IMAGE_BYTES as f64 / 1e6,
            if last > first {
                "; read fewer pages"
            } else {
                ""
            }
        ));
    }
    Ok(pdf)
}

#[cfg(all(test, feature = "parquet"))]
mod tests {
    use super::*;
    use lopdf::{dictionary, Object, Stream};

    /// A PDF whose pages each show one line of text, or nothing for an empty string.
    fn pdf(pages: &[&str]) -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let kids: Vec<Object> = pages
            .iter()
            .map(|line| {
                let ops = match line.is_empty() {
                    true => String::new(),
                    false => format!("BT /F1 12 Tf 72 720 Td ({line}) Tj ET"),
                };
                let content = doc.add_object(Stream::new(dictionary! {}, ops.into_bytes()));
                doc.add_object(dictionary! {
                    "Type" => "Page", "Parent" => pages_id, "Contents" => content,
                    "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                    "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
                })
                .into()
            })
            .collect();
        let count = kids.len() as i64;
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    fn read(bytes: &[u8], pages: &str, budget: usize) -> Result<PdfPages, Unread> {
        let pages = parse_pages(Some(pages)).unwrap();
        let deadline = Instant::now() + PARSE_DEADLINE;
        read_pages(bytes, &pages, budget, true, deadline)
    }

    #[test]
    fn pages_are_read_whole_within_the_budget() {
        assert_eq!(parse_pages(None), Ok(Pages { first: 1, last: None }));
        assert_eq!(parse_pages(Some("3-")), Ok(Pages { first: 3, last: None }));
        assert!(parse_pages(Some("7-3")).is_err());

        let file = pdf(&["alpha", "bravo", "charlie"]);
        let all = read(&file, "2-40", 10_000).unwrap();
        assert_eq!((all.page_count, all.first, all.last), (3, 2, 3));
        assert_eq!(all.text, "--- page 2 ---\nbravo\n--- page 3 ---\ncharlie\n");
        // The cut holds the pages shown, and only them.
        let cut = lopdf::Document::load_mem(&all.document.unwrap().unwrap()).unwrap();
        assert_eq!(cut.get_pages().len(), 2);

        // Room for one page: the next call starts after it.
        let one = read(&file, "1-", 25).unwrap();
        assert_eq!(
            (one.last, one.text.as_str()),
            (1, "--- page 1 ---\nalpha\n")
        );

        assert!(matches!(read(&file, "4", 10_000), Err(Unread::Refused(_))));
        let scan = read(&pdf(&["", ""]), "1-2", 10_000).unwrap();
        assert_eq!(scan.text, "");
        assert_eq!(
            scan.notes,
            ["Pages 1-2 have no text layer: the PDF is likely a scan."]
        );
    }
}
