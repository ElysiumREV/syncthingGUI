use qrcode::{Color, QrCode};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Renders a crisp, high-contrast QR code with quiet-zone padding into a Slint Image.
pub fn render_qr_image(data: &str) -> Option<Image> {
    let trimmed = data.trim();
    if trimmed.is_empty() {
        return None;
    }

    let code = QrCode::new(trimmed.as_bytes()).ok()?;
    let width = code.width();
    let quiet = 2usize;
    let total_modules = width + quiet * 2;
    let scale = (220 / total_modules).max(3);
    let img_size = (total_modules * scale) as u32;

    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(img_size, img_size);
    let pixels = buffer.make_mut_bytes();

    // Fill crisp white background
    pixels.fill(255);

    let dark: [u8; 4] = [17, 19, 24, 255]; // #111318

    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == Color::Dark {
                let px0 = (x + quiet) * scale;
                let py0 = (y + quiet) * scale;
                for dy in 0..scale {
                    let row_start = ((py0 + dy) * img_size as usize + px0) * 4;
                    for dx in 0..scale {
                        let idx = row_start + dx * 4;
                        pixels[idx..idx + 4].copy_from_slice(&dark);
                    }
                }
            }
        }
    }

    Some(Image::from_rgba8(buffer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_qr_code_matrix() {
        let code = QrCode::new(b"ABCDEFG-1234567-HIJKLMN-OPQRSTU").unwrap();
        assert!(code.width() >= 21);
    }
}
