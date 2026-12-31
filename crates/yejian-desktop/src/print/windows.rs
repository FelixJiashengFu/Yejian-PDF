//! Native Windows printing using `comdlg32` (`PrintDlgW`), `gdi32`, and `kernel32` FFI.
//! Zero extra crate dependencies required.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbaImage;
use yejian_core::{
    DESKTOP_MAX_PRINT_DIM, DocumentAnnotations, PrintOptions, ThemeRenderOptions, YejianDocument,
    compute_print_dest_rect, render_print_page, resolve_print_pages,
};

use super::{NativePrintOutcome, sanitize_job_title};

// Win32 constants
const PD_NOPAGENUMS: u32 = 0x0000_0008;
const PD_NOSELECTION: u32 = 0x0000_0004;
const PD_COLLATE: u32 = 0x0000_0010;
const PD_RETURNDC: u32 = 0x0000_0100;
const PD_USEDEVMODECOPIESANDCOLLATE: u32 = 0x0004_0000;

const PDERR_NODEFAULTPRN: u32 = 0x1008;
const PDERR_NODEVICES: u32 = 0x1007;

const HORZRES: i32 = 8;
const VERTRES: i32 = 10;
const LOGPIXELSX: i32 = 88;
const LOGPIXELSY: i32 = 90;

const HALFTONE: i32 = 4;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;

#[cfg_attr(target_pointer_width = "64", repr(C))]
#[cfg_attr(target_pointer_width = "32", repr(C, packed(1)))]
struct PrintDlgW {
    l_struct_size: u32,
    hwnd_owner: *mut c_void,
    h_dev_mode: *mut c_void,
    h_dev_names: *mut c_void,
    h_dc: *mut c_void,
    flags: u32,
    n_from_page: u16,
    n_to_page: u16,
    n_min_page: u16,
    n_max_page: u16,
    n_copies: u16,
    h_instance: *mut c_void,
    l_cust_data: isize,
    lpfn_print_hook: *const c_void,
    lpfn_setup_hook: *const c_void,
    lp_print_template_name: *const u16,
    lp_setup_template_name: *const u16,
    h_print_template: *mut c_void,
    h_setup_template: *mut c_void,
}

impl Default for PrintDlgW {
    fn default() -> Self {
        Self {
            l_struct_size: std::mem::size_of::<Self>() as u32,
            hwnd_owner: null_mut(),
            h_dev_mode: null_mut(),
            h_dev_names: null_mut(),
            h_dc: null_mut(),
            flags: 0,
            n_from_page: 1,
            n_to_page: 1,
            n_min_page: 1,
            n_max_page: 1,
            n_copies: 1,
            h_instance: null_mut(),
            l_cust_data: 0,
            lpfn_print_hook: null(),
            lpfn_setup_hook: null(),
            lp_print_template_name: null(),
            lp_setup_template_name: null(),
            h_print_template: null_mut(),
            h_setup_template: null_mut(),
        }
    }
}

#[repr(C)]
struct DocInfoW {
    cb_size: i32,
    lpsz_doc_name: *const u16,
    lpsz_output: *const u16,
    lpsz_datatype: *const u16,
    fw_type: u32,
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    bmi_header: BitmapInfoHeader,
    bmi_colors: [u32; 1],
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn PrintDlgW(lppd: *mut PrintDlgW) -> i32;
    fn CommDlgExtendedError() -> u32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn StartDocW(hdc: *mut c_void, lpdi: *const DocInfoW) -> i32;
    fn EndDoc(hdc: *mut c_void) -> i32;
    fn AbortDoc(hdc: *mut c_void) -> i32;
    fn StartPage(hdc: *mut c_void) -> i32;
    fn EndPage(hdc: *mut c_void) -> i32;
    fn GetDeviceCaps(hdc: *mut c_void, index: i32) -> i32;
    fn SetStretchBltMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetBrushOrgEx(hdc: *mut c_void, x: i32, y: i32, lppt: *mut c_void) -> i32;
    fn StretchDIBits(
        hdc: *mut c_void,
        x_dest: i32,
        y_dest: i32,
        dest_width: i32,
        dest_height: i32,
        x_src: i32,
        y_src: i32,
        src_width: i32,
        src_height: i32,
        lp_bits: *const c_void,
        lpbmi: *const BitmapInfo,
        i_usage: u32,
        rop: u32,
    ) -> i32;
    fn DeleteDC(hdc: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
}

/// RAII wrapper ensuring `hDC`, `hDevMode`, and `hDevNames` are always released.
struct PrintDlgGuard {
    pd: PrintDlgW,
}

impl Drop for PrintDlgGuard {
    fn drop(&mut self) {
        // SAFETY: Handles come directly from `PrintDlgW` and are owned uniquely by this guard.
        unsafe {
            if !self.pd.h_dc.is_null() {
                DeleteDC(self.pd.h_dc);
                self.pd.h_dc = null_mut();
            }
            if !self.pd.h_dev_mode.is_null() {
                GlobalFree(self.pd.h_dev_mode);
                self.pd.h_dev_mode = null_mut();
            }
            if !self.pd.h_dev_names.is_null() {
                GlobalFree(self.pd.h_dev_names);
                self.pd.h_dev_names = null_mut();
            }
        }
    }
}

/// Encode a sanitized job title as a null-terminated UTF-16 buffer for `DOCINFOW`.
pub(crate) fn encode_job_title_utf16(raw: &str) -> Vec<u16> {
    let clean = sanitize_job_title(raw);
    let mut out: Vec<u16> = clean.encode_utf16().collect();
    out.push(0);
    out
}

/// Convert an unpremultiplied RGBA8 bitmap (composited onto white) to a top-down
/// 24-bit BGR DIB buffer with 4-byte-aligned row stride.
pub(crate) fn rgba_to_topdown_bgr24(img: &RgbaImage) -> (Vec<u8>, usize) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let stride = (w * 3 + 3) & !3;
    let mut buf = vec![0xFFu8; stride * h];
    let src = img.as_raw();
    for y in 0..h {
        let dst_row = &mut buf[y * stride..y * stride + w * 3];
        let src_row = &src[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let r = u32::from(src_row[x * 4]);
            let g = u32::from(src_row[x * 4 + 1]);
            let b = u32::from(src_row[x * 4 + 2]);
            let a = u32::from(src_row[x * 4 + 3]);
            // Composite over opaque white paper.
            let inv = 255 - a;
            let out_r = ((r * a + 255 * inv + 127) / 255) as u8;
            let out_g = ((g * a + 255 * inv + 127) / 255) as u8;
            let out_b = ((b * a + 255 * inv + 127) / 255) as u8;
            dst_row[x * 3] = out_b;
            dst_row[x * 3 + 1] = out_g;
            dst_row[x * 3 + 2] = out_r;
        }
    }
    (buf, stride)
}

fn blit_page_to_dc(
    hdc: *mut c_void,
    img: &RgbaImage,
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
) -> bool {
    let (bgr, _stride) = rgba_to_topdown_bgr24(img);
    let bmi = BitmapInfo {
        bmi_header: BitmapInfoHeader {
            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            bi_width: img.width() as i32,
            // Negative height denotes top-down row ordering.
            bi_height: -(img.height() as i32),
            bi_planes: 1,
            bi_bit_count: 24,
            bi_compression: BI_RGB,
            bi_size_image: bgr.len() as u32,
            bi_x_pels_per_meter: 0,
            bi_y_pels_per_meter: 0,
            bi_clr_used: 0,
            bi_clr_important: 0,
        },
        bmi_colors: [0],
    };
    // SAFETY: `hdc` is an active printer DC, `bgr` matches `bmi` dimensions and stays alive
    // for the full synchronous `StretchDIBits` call.
    unsafe {
        SetStretchBltMode(hdc, HALFTONE);
        SetBrushOrgEx(hdc, 0, 0, null_mut());
        let rows = StretchDIBits(
            hdc,
            dst_x,
            dst_y,
            dst_w,
            dst_h,
            0,
            0,
            img.width() as i32,
            img.height() as i32,
            bgr.as_ptr().cast::<c_void>(),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        rows > 0
    }
}

/// Show the native Windows print dialog and stream selected pages through GDI.
#[allow(clippy::too_many_arguments)]
pub fn print_document_native(
    doc: &YejianDocument,
    annotations: Option<&DocumentAnnotations>,
    theme: Option<&ThemeRenderOptions>,
    options: &PrintOptions,
    job_title: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> NativePrintOutcome {
    if cancel.load(Ordering::Relaxed) {
        return NativePrintOutcome::Cancelled;
    }

    let pages = match resolve_print_pages(&options.page_range, doc.page_count()) {
        Ok(p) => p,
        Err(e) => return NativePrintOutcome::Error(e.to_string()),
    };

    let mut guard = PrintDlgGuard {
        pd: PrintDlgW {
            flags: PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_NOSELECTION | PD_NOPAGENUMS,
            n_copies: 1,
            ..PrintDlgW::default()
        },
    };

    // SAFETY: `guard.pd` is properly initialized with exact Win32 ABI size and flags.
    let dialog_ok = unsafe { PrintDlgW(&mut guard.pd) };
    if dialog_ok == 0 {
        // SAFETY: `CommDlgExtendedError` reads the calling thread's dialog error code.
        let err = unsafe { CommDlgExtendedError() };
        return if err == 0 {
            NativePrintOutcome::Cancelled
        } else if err == PDERR_NODEFAULTPRN || err == PDERR_NODEVICES {
            NativePrintOutcome::Error(
                crate::i18n::tr(
                    "未检测到可用的系统打印机，请先安装或选择打印机，或改用“另存为打印 PDF”。",
                    "No printer is installed on this system. Install a printer or use Save as PDF.",
                )
                .to_string(),
            )
        } else {
            NativePrintOutcome::Error(crate::trf!(
                "无法打开系统打印对话框 (错误码 0x{err:04X})",
                "Could not open the system print dialog (error 0x{err:04X})"
            ))
        };
    }

    let hdc = guard.pd.h_dc;
    if hdc.is_null() {
        return NativePrintOutcome::Error(
            crate::i18n::tr(
                "系统未返回有效的打印设备上下文。",
                "Windows did not return a valid printer device context.",
            )
            .to_string(),
        );
    }

    // SAFETY: `hdc` is a valid printer DC returned by `PrintDlgW`.
    let (horz_res, vert_res, dpi_x, dpi_y) = unsafe {
        (
            GetDeviceCaps(hdc, HORZRES).max(1) as f32,
            GetDeviceCaps(hdc, VERTRES).max(1) as f32,
            GetDeviceCaps(hdc, LOGPIXELSX).max(72) as f32,
            GetDeviceCaps(hdc, LOGPIXELSY).max(72) as f32,
        )
    };
    let render_dpi = (dpi_x.max(dpi_y) as u32).clamp(72, 300);
    let copies = guard.pd.n_copies.max(1) as usize;
    let collate = (guard.pd.flags & PD_COLLATE) != 0;
    let total_steps = pages.len() * copies;
    let mut done_steps = 0usize;
    on_progress(0, total_steps);

    let title_utf16 = encode_job_title_utf16(job_title);
    let doc_info = DocInfoW {
        cb_size: std::mem::size_of::<DocInfoW>() as i32,
        lpsz_doc_name: title_utf16.as_ptr(),
        lpsz_output: null(),
        lpsz_datatype: null(),
        fw_type: 0,
    };

    // SAFETY: `doc_info` and `title_utf16` remain alive for `StartDocW`.
    let job_id = unsafe { StartDocW(hdc, &doc_info) };
    if job_id <= 0 {
        return NativePrintOutcome::Error(
            crate::i18n::tr(
                "无法启动打印任务，请检查打印机状态。",
                "Could not start the print job. Check the printer status.",
            )
            .to_string(),
        );
    }

    let render_and_emit = |page_num: u32| -> Result<(RgbaImage, i32, i32, i32, i32), String> {
        let rendered = render_print_page(
            doc,
            page_num,
            render_dpi,
            DESKTOP_MAX_PRINT_DIM,
            options.color_mode,
            theme,
            annotations,
            options.include_annotations,
            options.rotation,
        )
        .map_err(|e| e.to_string())?;
        let dest = compute_print_dest_rect(
            rendered.page_size_pt.width,
            rendered.page_size_pt.height,
            horz_res,
            vert_res,
            dpi_x,
            dpi_y,
            options.scale_mode,
            options.auto_orientation,
        );
        let img = if dest.rotated_90 {
            image::imageops::rotate90(&rendered.image)
        } else {
            rendered.image
        };
        Ok((
            img,
            dest.dst_x.round() as i32,
            dest.dst_y.round() as i32,
            dest.dst_w.round().max(1.0) as i32,
            dest.dst_h.round().max(1.0) as i32,
        ))
    };

    let abort = |hdc: *mut c_void| {
        // SAFETY: Aborts the active GDI print job on error or cancellation.
        unsafe {
            AbortDoc(hdc);
        }
    };

    if collate {
        for _copy in 0..copies {
            for &page_num in &pages {
                if cancel.load(Ordering::Relaxed) {
                    abort(hdc);
                    return NativePrintOutcome::Cancelled;
                }
                let (img, dx, dy, dw, dh) = match render_and_emit(page_num) {
                    Ok(v) => v,
                    Err(e) => {
                        abort(hdc);
                        return NativePrintOutcome::Error(e);
                    }
                };
                // SAFETY: Valid active print job on `hdc`.
                let sp = unsafe { StartPage(hdc) };
                if sp <= 0 || !blit_page_to_dc(hdc, &img, dx, dy, dw, dh) {
                    abort(hdc);
                    return NativePrintOutcome::Error(
                        crate::i18n::tr(
                            "发送页面到打印机失败。",
                            "Failed to send page image to the printer.",
                        )
                        .to_string(),
                    );
                }
                let ep = unsafe { EndPage(hdc) };
                if ep <= 0 {
                    abort(hdc);
                    return NativePrintOutcome::Error(
                        crate::i18n::tr("结束打印页失败。", "Failed to finish the printed page.")
                            .to_string(),
                    );
                }
                done_steps += 1;
                on_progress(done_steps, total_steps);
            }
        }
    } else {
        for &page_num in &pages {
            if cancel.load(Ordering::Relaxed) {
                abort(hdc);
                return NativePrintOutcome::Cancelled;
            }
            let (img, dx, dy, dw, dh) = match render_and_emit(page_num) {
                Ok(v) => v,
                Err(e) => {
                    abort(hdc);
                    return NativePrintOutcome::Error(e);
                }
            };
            for _copy in 0..copies {
                if cancel.load(Ordering::Relaxed) {
                    abort(hdc);
                    return NativePrintOutcome::Cancelled;
                }
                // SAFETY: Valid active print job on `hdc`.
                let sp = unsafe { StartPage(hdc) };
                if sp <= 0 || !blit_page_to_dc(hdc, &img, dx, dy, dw, dh) {
                    abort(hdc);
                    return NativePrintOutcome::Error(
                        crate::i18n::tr(
                            "发送页面到打印机失败。",
                            "Failed to send page image to the printer.",
                        )
                        .to_string(),
                    );
                }
                let ep = unsafe { EndPage(hdc) };
                if ep <= 0 {
                    abort(hdc);
                    return NativePrintOutcome::Error(
                        crate::i18n::tr("结束打印页失败。", "Failed to finish the printed page.")
                            .to_string(),
                    );
                }
                done_steps += 1;
                on_progress(done_steps, total_steps);
            }
        }
    }

    // SAFETY: All pages succeeded; finalize the GDI print job.
    let ed = unsafe { EndDoc(hdc) };
    if ed <= 0 {
        return NativePrintOutcome::Error(
            crate::i18n::tr("提交打印任务失败。", "Failed to finalize the print job.").to_string(),
        );
    }

    NativePrintOutcome::Completed { pages: total_steps }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn print_dlg_w_has_exact_win32_size() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<PrintDlgW>(), 120);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(std::mem::size_of::<PrintDlgW>(), 66);
    }

    #[test]
    fn rgba_to_topdown_bgr24_pads_rows_and_composites_over_white() {
        // 3 pixels wide -> 9 bytes RGB padded to 12-byte stride.
        let mut img = RgbaImage::new(3, 2);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255])); // opaque red -> BGR (0,0,255)
        img.put_pixel(1, 0, Rgba([0, 255, 0, 255])); // opaque green -> BGR (0,255,0)
        img.put_pixel(2, 0, Rgba([0, 0, 255, 255])); // opaque blue -> BGR (255,0,0)
        img.put_pixel(0, 1, Rgba([0, 0, 0, 0])); // transparent -> white (255,255,255)
        img.put_pixel(1, 1, Rgba([0, 0, 0, 128])); // semi-transparent black -> ~gray 127
        img.put_pixel(2, 1, Rgba([255, 255, 255, 255]));

        let (buf, stride) = rgba_to_topdown_bgr24(&img);
        assert_eq!(stride, 12);
        assert_eq!(buf.len(), 24);
        assert_eq!(&buf[0..3], &[0, 0, 255]);
        assert_eq!(&buf[3..6], &[0, 255, 0]);
        assert_eq!(&buf[6..9], &[255, 0, 0]);
        assert_eq!(&buf[12..15], &[255, 255, 255]);
        assert!((buf[15] as i32 - 127).abs() <= 1);
    }

    #[test]
    fn encode_job_title_strips_control_chars_and_null_terminates() {
        let encoded = encode_job_title_utf16("报告\0\n第一版");
        assert_eq!(encoded.last().copied(), Some(0));
        let decoded = String::from_utf16(&encoded[..encoded.len() - 1]).unwrap();
        assert_eq!(decoded, "报告第一版");
        let empty = encode_job_title_utf16("\n\t");
        assert_eq!(
            String::from_utf16(&empty[..empty.len() - 1]).unwrap(),
            "Yejian PDF Document"
        );
    }
}
