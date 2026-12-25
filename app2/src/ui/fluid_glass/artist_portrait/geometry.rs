pub(super) fn photo_diameter(slot: f32, source: [u32; 2], scale: f32) -> f32 {
    slot.min(source[0].min(source[1]) as f32 / scale.max(1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circular_crop_never_stretches_panorama_or_upscales_tiny_art() {
        assert_eq!(photo_diameter(178., [1600, 900], 2.), 178.);
        assert_eq!(photo_diameter(92., [1000, 64], 2.), 32.);
        assert_eq!(photo_diameter(92., [64, 32], 1.), 32.);
        assert_eq!(photo_diameter(36., [250, 250], 1.5), 36.);
    }
}
