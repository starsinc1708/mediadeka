#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Region {
    pub area: usize,
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Region {
    pub(super) fn width(self) -> u32 {
        self.right - self.left + 1
    }

    pub(super) fn height(self) -> u32 {
        self.bottom - self.top + 1
    }

    pub(super) fn ratio(self) -> f32 {
        self.width() as f32 / self.height() as f32
    }
}

pub(super) fn color_regions(
    image: &image::RgbaImage,
    color: [u8; 3],
    tolerance: u8,
    minimum_area: usize,
) -> Vec<Region> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let matches = |x: usize, y: usize| {
        let pixel = image.get_pixel(x as u32, y as u32).0;
        (0..3).all(|channel| pixel[channel].abs_diff(color[channel]) <= tolerance)
    };
    let mut seen = vec![false; width * height];
    let mut regions = Vec::new();
    let mut stack = Vec::new();
    for y in 0..height {
        for x in 0..width {
            if seen[y * width + x] || !matches(x, y) {
                continue;
            }
            let mut region = Region {
                area: 0,
                left: x as u32,
                top: y as u32,
                right: x as u32,
                bottom: y as u32,
            };
            let mut area = 0;
            stack.push((x, y));
            seen[y * width + x] = true;
            while let Some((cx, cy)) = stack.pop() {
                area += 1;
                region.area = area;
                region.left = region.left.min(cx as u32);
                region.top = region.top.min(cy as u32);
                region.right = region.right.max(cx as u32);
                region.bottom = region.bottom.max(cy as u32);
                for (nx, ny) in [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ] {
                    if nx < width && ny < height && !seen[ny * width + nx] && matches(nx, ny) {
                        seen[ny * width + nx] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            if area >= minimum_area {
                regions.push(region);
            }
        }
    }
    regions.sort_by_key(|region| (region.top, region.left));
    regions
}

pub(super) fn changed_region(
    rest: &image::RgbaImage,
    active: &image::RgbaImage,
    from_y: u32,
    threshold: u8,
) -> Option<Region> {
    let mut region: Option<Region> = None;
    for y in from_y..rest.height() {
        for x in 0..rest.width() {
            let before = rest.get_pixel(x, y).0;
            let after = active.get_pixel(x, y).0;
            if (0..3).any(|channel| before[channel].abs_diff(after[channel]) > threshold) {
                let pixel = Region {
                    area: 1,
                    left: x,
                    top: y,
                    right: x,
                    bottom: y,
                };
                region = Some(match region {
                    Some(current) => Region {
                        area: current.area + 1,
                        left: current.left.min(pixel.left),
                        top: current.top.min(pixel.top),
                        right: current.right.max(pixel.right),
                        bottom: current.bottom.max(pixel.bottom),
                    },
                    None => pixel,
                });
            }
        }
    }
    region
}

pub(super) fn ink_count(image: &image::RgbaImage, region: Region, minimum: u8) -> usize {
    let mut count = 0;
    for y in region.top..=region.bottom.min(image.height() - 1) {
        for x in region.left..=region.right.min(image.width() - 1) {
            let pixel = image.get_pixel(x, y).0;
            if pixel[0].max(pixel[1]).max(pixel[2]) >= minimum {
                count += 1;
            }
        }
    }
    count
}
