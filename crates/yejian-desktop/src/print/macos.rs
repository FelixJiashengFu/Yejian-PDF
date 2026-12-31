//! Native macOS printing using `PDFKit` and `NSPrintOperation` on the main thread.
//! Uses the existing `objc2` dependency with zero extra Cargo.toml crates or features.

use std::ffi::{CString, c_void};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{MainThreadMarker, msg_send};
use yejian_core::PrintScaleMode;

use super::{NativePrintOutcome, sanitize_job_title};

#[cfg(target_pointer_width = "64")]
type CgFloat = f64;
#[cfg(target_pointer_width = "32")]
type CgFloat = f32;

// Ensure PDFKit is linked so `PDFDocument` is registered with the ObjC runtime.
#[link(name = "PDFKit", kind = "framework")]
unsafe extern "C" {}

// PDFPrintScalingMode values from PDFKit:
// kPDFPrintPageScaleNone = 0, kPDFPrintPageScaleToFit = 1.
const PDF_PRINT_PAGE_SCALE_NONE: isize = 0;
const PDF_PRINT_PAGE_SCALE_TO_FIT: isize = 1;

/// Present the native macOS print panel synchronously on the **main thread**.
///
/// Running synchronously keeps the `NSData`, `PDFDocument`, `NSPrintInfo`, and
/// `NSPrintOperation` alive until the user finishes or cancels the print panel.
pub fn present_native_print_dialog(
    pdf_bytes: &[u8],
    page_count: usize,
    job_title: &str,
    scale_mode: PrintScaleMode,
    auto_orientation: bool,
) -> NativePrintOutcome {
    if MainThreadMarker::new().is_none() {
        return NativePrintOutcome::Error(
            crate::i18n::tr(
                "macOS 打印面板必须在主线程打开。",
                "The macOS print panel must be opened on the main thread.",
            )
            .to_string(),
        );
    }

    autoreleasepool(|_| {
        let Some(ns_data_cls) = AnyClass::get(c"NSData") else {
            return NativePrintOutcome::Error("NSData class unavailable".to_string());
        };
        let Some(pdf_doc_cls) = AnyClass::get(c"PDFDocument") else {
            return NativePrintOutcome::Error("PDFKit PDFDocument class unavailable".to_string());
        };
        let Some(print_info_cls) = AnyClass::get(c"NSPrintInfo") else {
            return NativePrintOutcome::Error("NSPrintInfo class unavailable".to_string());
        };
        let Some(ns_string_cls) = AnyClass::get(c"NSString") else {
            return NativePrintOutcome::Error("NSString class unavailable".to_string());
        };

        // SAFETY: Valid ObjC class references and message signatures from Foundation/AppKit/PDFKit.
        unsafe {
            let ns_data: Option<Retained<AnyObject>> = msg_send![
                ns_data_cls,
                dataWithBytes: pdf_bytes.as_ptr().cast::<c_void>(),
                length: pdf_bytes.len()
            ];
            let Some(ns_data) = ns_data else {
                return NativePrintOutcome::Error(
                    crate::i18n::tr(
                        "无法为打印创建 PDF 数据缓冲区。",
                        "Could not allocate PDF buffer for printing.",
                    )
                    .to_string(),
                );
            };

            let allocated: *mut AnyObject = msg_send![pdf_doc_cls, alloc];
            let pdf_doc: Option<Retained<AnyObject>> = msg_send![allocated, initWithData: &*ns_data];
            let Some(pdf_doc) = pdf_doc else {
                return NativePrintOutcome::Error(
                    crate::i18n::tr(
                        "PDFKit 无法解析待打印的 PDF 数据。",
                        "PDFKit could not parse the print PDF data.",
                    )
                    .to_string(),
                );
            };

            let shared_info: Option<Retained<AnyObject>> = msg_send![print_info_cls, sharedPrintInfo];
            let Some(shared_info) = shared_info else {
                return NativePrintOutcome::Error("NSPrintInfo.sharedPrintInfo returned nil".to_string());
            };
            let print_info: Option<Retained<AnyObject>> = msg_send![&*shared_info, copy];
            let Some(print_info) = print_info else {
                return NativePrintOutcome::Error("Could not copy NSPrintInfo".to_string());
            };

            let zero: CgFloat = 0.0;
            let _: () = msg_send![&*print_info, setTopMargin: zero];
            let _: () = msg_send![&*print_info, setBottomMargin: zero];
            let _: () = msg_send![&*print_info, setLeftMargin: zero];
            let _: () = msg_send![&*print_info, setRightMargin: zero];
            let _: () = msg_send![&*print_info, setHorizontallyCentered: Bool::YES];
            let _: () = msg_send![&*print_info, setVerticallyCentered: Bool::YES];

            let scaling = match scale_mode {
                PrintScaleMode::FitToPage => PDF_PRINT_PAGE_SCALE_TO_FIT,
                PrintScaleMode::ActualSize => PDF_PRINT_PAGE_SCALE_NONE,
            };
            let op: Option<Retained<AnyObject>> = msg_send![
                &*pdf_doc,
                printOperationForPrintInfo: &*print_info,
                scalingMode: scaling,
                autoRotate: Bool::new(auto_orientation)
            ];
            let Some(op) = op else {
                return NativePrintOutcome::Error(
                    crate::i18n::tr(
                        "无法创建系统打印操作。",
                        "Could not create the macOS print operation.",
                    )
                    .to_string(),
                );
            };

            if let Ok(c_title) = CString::new(sanitize_job_title(job_title)) {
                let ns_title: Option<Retained<AnyObject>> =
                    msg_send![ns_string_cls, stringWithUTF8String: c_title.as_ptr()];
                if let Some(ns_title) = ns_title {
                    let _: () = msg_send![&*op, setJobTitle: &*ns_title];
                }
            }

            let _: () = msg_send![&*op, setShowsPrintPanel: Bool::YES];
            let _: () = msg_send![&*op, setShowsProgressPanel: Bool::YES];

            let ran: Bool = msg_send![&*op, runOperation];
            if ran.as_bool() {
                NativePrintOutcome::Completed { pages: page_count }
            } else {
                NativePrintOutcome::Cancelled
            }
        }
    })
}
