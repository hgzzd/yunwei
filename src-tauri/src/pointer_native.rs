use crate::pointer_session::NativeButtonState;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NativeCursorPoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

pub(crate) trait NativePointerPort {
    fn drag_threshold_physical(&self) -> (f64, f64);
    fn cursor_position(&self) -> Result<NativeCursorPoint, ()>;
    fn primary_button_state(&self) -> NativeButtonState;
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SystemNativePointer;

#[cfg(target_os = "windows")]
impl NativePointerPort for SystemNativePointer {
    fn drag_threshold_physical(&self) -> (f64, f64) {
        #[link(name = "user32")]
        extern "system" {
            fn GetSystemMetrics(index: i32) -> i32;
        }
        let x = unsafe { GetSystemMetrics(68) }.max(1);
        let y = unsafe { GetSystemMetrics(69) }.max(1);
        (f64::from(x), f64::from(y))
    }

    fn cursor_position(&self) -> Result<NativeCursorPoint, ()> {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetCursorPos(point: *mut Point) -> i32;
        }
        let mut point = Point { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err(());
        }
        Ok(NativeCursorPoint {
            x: f64::from(point.x),
            y: f64::from(point.y),
        })
    }

    fn primary_button_state(&self) -> NativeButtonState {
        #[link(name = "user32")]
        extern "system" {
            fn GetAsyncKeyState(key: i32) -> i16;
        }
        if unsafe { GetAsyncKeyState(0x01) } < 0 {
            NativeButtonState::Pressed
        } else {
            NativeButtonState::Released
        }
    }
}

#[cfg(not(target_os = "windows"))]
impl NativePointerPort for SystemNativePointer {
    fn drag_threshold_physical(&self) -> (f64, f64) {
        (4.0, 4.0)
    }
    fn cursor_position(&self) -> Result<NativeCursorPoint, ()> {
        Err(())
    }
    fn primary_button_state(&self) -> NativeButtonState {
        NativeButtonState::Unreadable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailingPointer;
    impl NativePointerPort for FailingPointer {
        fn drag_threshold_physical(&self) -> (f64, f64) {
            (6.0, 8.0)
        }
        fn cursor_position(&self) -> Result<NativeCursorPoint, ()> {
            Err(())
        }
        fn primary_button_state(&self) -> NativeButtonState {
            NativeButtonState::Unreadable
        }
    }

    #[test]
    fn narrow_port_exposes_explicit_unreadable_failure_paths() {
        let port = FailingPointer;
        assert_eq!(port.drag_threshold_physical(), (6.0, 8.0));
        assert_eq!(port.cursor_position(), Err(()));
        assert_eq!(port.primary_button_state(), NativeButtonState::Unreadable);
    }
}
