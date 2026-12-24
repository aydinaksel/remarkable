use std::path::{Path, PathBuf};
use std::process::Output;

use tiny_skia::Pixmap;
use tokio::process::Command;

const MUTOOL_PROGRAM: &str = "mutool";
const PAGE_LISTING_PREFIX: &str = "page ";

#[derive(Debug, thiserror::Error)]
pub enum PdfPageProblem {
    #[error("writing the PDF for mutool failed: {0}")]
    Staging(std::io::Error),
    #[error("starting mutool failed: {0}")]
    Start(std::io::Error),
    #[error("mutool could not read the PDF: {0}")]
    Reading(String),
    #[error("the PDF has {count} pages, so it has no page {page}")]
    OutOfRange { page: u32, count: u32 },
    #[error("mutool could not draw PDF page {page}: {message}")]
    Drawing { page: u32, message: String },
    #[error("mutool's image of PDF page {page} could not be decoded: {message}")]
    Decoding { page: u32, message: String },
}

struct StagedFile(PathBuf);

impl Drop for StagedFile {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.0) {
            tracing::warn!(
                path = %self.0.display(),
                error.message = %error,
                "removing a staged PDF failed: {{error.message}}"
            );
        }
    }
}

async fn mutool(arguments: &[&std::ffi::OsStr]) -> Result<Output, PdfPageProblem> {
    Command::new(MUTOOL_PROGRAM)
        .args(arguments)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(PdfPageProblem::Start)
}

fn failure_message(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

async fn page_count(path: &Path) -> Result<u32, PdfPageProblem> {
    let output = mutool(&["show".as_ref(), path.as_os_str(), "pages".as_ref()]).await?;
    if !output.status.success() {
        return Err(PdfPageProblem::Reading(failure_message(&output)));
    }
    let listed = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.starts_with(PAGE_LISTING_PREFIX))
        .count();
    Ok(u32::try_from(listed).unwrap_or(u32::MAX))
}

pub async fn draw_pdf_page(
    pdf: &[u8],
    source_page_index: u32,
    dots_per_inch: f32,
) -> Result<Pixmap, PdfPageProblem> {
    let page = source_page_index.saturating_add(1);
    let staged =
        StagedFile(std::env::temp_dir().join(format!("remarkable-{}.pdf", uuid::Uuid::new_v4())));
    tokio::fs::write(&staged.0, pdf)
        .await
        .map_err(PdfPageProblem::Staging)?;
    let count = page_count(&staged.0).await?;
    if page > count {
        return Err(PdfPageProblem::OutOfRange { page, count });
    }
    let resolution = dots_per_inch.to_string();
    let page_argument = page.to_string();
    let output = mutool(&[
        "draw".as_ref(),
        "-q".as_ref(),
        "-F".as_ref(),
        "png".as_ref(),
        "-o".as_ref(),
        "-".as_ref(),
        "-r".as_ref(),
        resolution.as_ref(),
        staged.0.as_os_str(),
        page_argument.as_ref(),
    ])
    .await?;
    if !output.status.success() {
        return Err(PdfPageProblem::Drawing {
            page,
            message: failure_message(&output),
        });
    }
    Pixmap::decode_png(&output.stdout).map_err(|error| PdfPageProblem::Decoding {
        page,
        message: error.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::{PdfPageProblem, draw_pdf_page};

    const ONE_POINT_PER_PIXEL: f32 = 72.0;

    async fn sample_pdf() -> Vec<u8> {
        let title = crate::upload::DocumentTitle::try_from("Sample".to_owned()).unwrap();
        crate::brief::markdown_to_pdf(title, "# Sample\n\nText.")
            .await
            .unwrap()
            .bytes
    }

    #[tokio::test]
    async fn a_page_is_drawn_at_the_requested_resolution() {
        let pixmap = draw_pdf_page(&sample_pdf().await, 0, ONE_POINT_PER_PIXEL)
            .await
            .unwrap();

        assert_eq!((pixmap.width(), pixmap.height()), (448, 597));
    }

    #[tokio::test]
    async fn a_page_past_the_end_is_refused() {
        let outcome = draw_pdf_page(&sample_pdf().await, 5, ONE_POINT_PER_PIXEL).await;

        assert!(matches!(
            outcome,
            Err(PdfPageProblem::OutOfRange { page: 6, count: 1 })
        ));
    }
}
