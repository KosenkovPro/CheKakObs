//! Native print engines require a file URL. Only an ephemeral, private
//! directory is writable here. The owner validates the bytes before saving.
use super::PdfSettings;
use std::{
    io::{self, Write},
    path::Path,
};
use vault::publish::PDF_LIMIT;

pub(super) fn write(view: &wry::WebView, settings: PdfSettings) -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("edition.pdf");
    render(view, settings, &path).ok_or_else(|| io::Error::other("WebKit PDF"))?;
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > PDF_LIMIT as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut output = io::stdout().lock();
    io::copy(&mut std::fs::File::open(path)?, &mut output)?;
    output.flush()
}

#[cfg(target_os = "linux")]
fn render(view: &wry::WebView, pdf: PdfSettings, path: &Path) -> Option<()> {
    use gtk::{
        PageOrientation, PageSetup, PaperSize, PrintSettings, Unit, glib, prelude::GtkSettingsExt,
    };
    use std::{cell::Cell, rc::Rc};
    use webkit2gtk::{PrintOperation, PrintOperationExt, SettingsExt, WebViewExt};
    use wry::WebViewExtUnix;

    // Restrict this dedicated process to GTK's file backend. Never fall
    // through to a physical default printer if the file backend is absent.
    let gtk_settings = gtk::Settings::default()?;
    gtk_settings.set_gtk_print_backends(Some("file"));
    if gtk_settings.gtk_print_backends().as_deref() != Some("file") {
        return None;
    }
    let web = view.webview();
    WebViewExt::settings(&web)?.set_print_backgrounds(pdf.backgrounds);
    let uri = glib::filename_to_uri(path, None).ok()?;
    let settings = PrintSettings::new();
    settings.set_printer("Print to File");
    settings.set("output-uri", Some(uri.as_str()));
    settings.set("output-file-format", Some("pdf"));
    settings.set_scale(pdf.scale() * 100.);
    let (width, height) = pdf.page_mm();
    let paper = PaperSize::new_custom("ckobs", "CheKakObs", width, height, Unit::Mm);
    let orientation = if pdf.landscape {
        PageOrientation::Landscape
    } else {
        PageOrientation::Portrait
    };
    settings.set_orientation(orientation);
    settings.set_paper_size(&paper);
    let setup = PageSetup::new();
    setup.set_paper_size(&paper);
    setup.set_orientation(orientation);
    let margin = pdf.margin_mm();
    setup.set_top_margin(margin, Unit::Mm);
    setup.set_bottom_margin(margin, Unit::Mm);
    setup.set_left_margin(margin, Unit::Mm);
    setup.set_right_margin(margin, Unit::Mm);
    let job = PrintOperation::new(&web);
    job.set_page_setup(&setup);
    job.set_print_settings(&settings);
    let done = Rc::new(Cell::new(None));
    let failed = done.clone();
    job.connect_failed(move |_, _| failed.set(Some(false)));
    let finished = done.clone();
    job.connect_finished(move |_| {
        if finished.get().is_none() {
            finished.set(Some(true));
        }
    });
    job.print();
    let context = glib::MainContext::default();
    while done.get().is_none() {
        context.iteration(true);
    }
    done.get()?.then_some(())
}

#[cfg(target_os = "macos")]
fn render(view: &wry::WebView, pdf: PdfSettings, path: &Path) -> Option<()> {
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPaperOrientation, NSPrintInfo, NSPrintJobSavingURL, NSPrintSaveJob};
    use objc2_foundation::{NSSize, NSString, NSURL};
    use wry::WebViewExtMacOS;

    let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
    let info = NSPrintInfo::new();
    let (width, height) = pdf.page_mm();
    let points = 72. / 25.4;
    info.setPaperSize(NSSize::new(width * points, height * points));
    info.setOrientation(if pdf.landscape {
        NSPaperOrientation::Landscape
    } else {
        NSPaperOrientation::Portrait
    });
    let margin = pdf.margin_mm() * points;
    info.setLeftMargin(margin);
    info.setRightMargin(margin);
    info.setTopMargin(margin);
    info.setBottomMargin(margin);
    info.setScalingFactor(pdf.scale());
    let web = view.webview();
    // SAFETY: this is the AppKit main thread. The job dictionary uses the
    // documented NSURL value for NSPrintJobSavingURL and lives through runOperation.
    let job = unsafe {
        info.setJobDisposition(NSPrintSaveJob);
        info.dictionary()
            .setObject_forKey(&url, ProtocolObject::from_ref(NSPrintJobSavingURL));
        web.configuration()
            .preferences()
            .setShouldPrintBackgrounds(pdf.backgrounds);
        web.printOperationWithPrintInfo(&info)
    };
    job.setShowsPrintPanel(false);
    job.setShowsProgressPanel(false);
    job.runOperation().then_some(())
}
