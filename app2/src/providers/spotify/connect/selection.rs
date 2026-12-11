use super::Device;

pub(crate) fn unique_target<'a>(devices: &'a [Device], id: &str) -> Option<&'a Device> {
    let mut candidates = devices.iter().filter(|device| device.id() == Some(id));
    let device = candidates.next()?;
    candidates.next().is_none().then_some(device)
}

pub(crate) fn active_target(devices: &[Device]) -> Option<&Device> {
    let mut active = devices.iter().filter(|device| device.is_active);
    let candidate = active.next()?;
    if active.next().is_some() {
        return None;
    }
    unique_target(devices, candidate.id()?).filter(|device| device.can_transfer())
}

pub(crate) fn confirms_transfer(devices: &[Device], device_id: &str) -> bool {
    active_target(devices).is_some_and(|active| active.id() == Some(device_id))
}

pub(crate) fn confirms_volume(devices: &[Device], device_id: &str, requested: u8) -> bool {
    active_target(devices).is_some_and(|active| {
        active.id() == Some(device_id)
            && active.can_set_volume()
            && active.volume_percent == Some(requested)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: Option<&str>, active: bool, restricted: bool) -> Device {
        Device {
            profile_id: "fixture".into(),
            id: id.map(str::to_owned),
            name: "Fixture".into(),
            device_type: "speaker".into(),
            is_active: active,
            volume_percent: Some(43),
            restricted,
            supports_volume: true,
        }
    }

    #[test]
    fn current_route_requires_a_single_active_unrestricted_unique_id() {
        let target = device(Some("target"), true, false);
        let other = device(Some("other"), false, false);
        for snapshot in [
            [target.clone(), other.clone()],
            [other.clone(), target.clone()],
        ] {
            assert_eq!(active_target(&snapshot), Some(&target));
            assert!(active_target(&snapshot).is_some_and(Device::can_set_volume));
            assert!(confirms_transfer(&snapshot, "target"));
            assert!(!confirms_transfer(&snapshot, "other"));
            assert!(confirms_volume(&snapshot, "target", 43));
            assert!(!confirms_volume(&snapshot, "target", 50));
        }
        assert_eq!(unique_target(std::slice::from_ref(&other), "target"), None);
        for invalid in [
            device(Some("target"), false, false),
            device(Some("other"), true, false),
            device(None, true, true),
        ] {
            for snapshot in [
                [invalid.clone(), target.clone()],
                [target.clone(), invalid.clone()],
            ] {
                assert_eq!(active_target(&snapshot), None);
                assert!(!confirms_transfer(&snapshot, "target"));
                assert!(!confirms_volume(&snapshot, "target", 43));
            }
        }
        assert_eq!(active_target(&[device(Some("target"), true, true)]), None);
        assert_eq!(active_target(&[device(None, true, false)]), None);
        let fixed = Device {
            supports_volume: false,
            ..target
        };
        assert_eq!(active_target(std::slice::from_ref(&fixed)), Some(&fixed));
        assert!(confirms_transfer(std::slice::from_ref(&fixed), "target"));
        assert!(!confirms_volume(std::slice::from_ref(&fixed), "target", 43));
    }
}
