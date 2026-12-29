//! Where the panel goes: a strip at one side of a screen, from top to bottom.

use super::Area;

/// The panel, as the user wants it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dock {
    pub is_right: bool,
    /// In logical pixels.
    pub width: f32,
}

impl Dock {
    /// In pixels. It leaves at least half of the screen to the others.
    pub fn pixels(self, scale: f32, screen: i32) -> i32 {
        ((self.width * scale).round() as i32).clamp(1, (screen / 2).max(1))
    }

    /// The strip at its side of an area.
    pub fn strip(self, area: Area, width: i32) -> Area {
        Area { x: if self.is_right { area.x + area.width - width } else { area.x }, width, ..area }
    }

    /// The area that is left once the panel next to it goes away.
    pub fn without(panel: Area, area: Area) -> Area {
        let is_beside = panel.x + panel.width == area.x || area.x + area.width == panel.x;
        if is_beside && (panel.y, panel.height) == (area.y, area.height) { Area { x: area.x.min(panel.x), width: area.width + panel.width, ..area } } else { area }
    }

    /// X11 only knows the space next to the sides of the whole desktop. In a side that another screen
    /// continues, the panel would take the space of that one too.
    #[cfg(not(windows))]
    pub fn is_free(self, screen: Area, screens: &[Area], root: i32) -> bool {
        let beyond = if self.is_right { Area { width: root - screen.x, ..screen } } else { Area { x: 0, width: screen.x + screen.width, ..screen } };
        screens.iter().all(|&other| other == screen || other.common(beyond).is_none())
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    const fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area { x, y, width, height }
    }
    const RIGHT: Dock = Dock { is_right: true, width: 400.0 };
    const LEFT: Dock = Dock { is_right: false, width: 400.0 };

    #[test]
    fn goes_to_its_side() {
        let screen = area(1600, 32, 1200, 768);
        assert_eq!(RIGHT.strip(screen, 400), area(2400, 32, 400, 768));
        assert_eq!(LEFT.strip(screen, 400), area(1600, 32, 400, 768));
        assert_eq!(RIGHT.pixels(1.25, 2560), 500);
        assert_eq!(RIGHT.pixels(2.0, 1000), 500);
    }

    #[test]
    fn leaves_its_space() {
        let whole = area(0, 32, 1200, 768);
        assert_eq!(Dock::without(RIGHT.strip(whole, 400), area(0, 32, 800, 768)), whole);
        assert_eq!(Dock::without(LEFT.strip(whole, 400), area(400, 32, 800, 768)), whole);
        // It was already given back, or the panel was in another screen.
        assert_eq!(Dock::without(RIGHT.strip(whole, 400), whole), whole);
        assert_eq!(Dock::without(area(1200, 0, 400, 600), whole), whole);
    }

    #[test]
    fn never_takes_the_space_of_another_screen() {
        let beside = [area(0, 0, 1600, 900), area(1600, 0, 1200, 800)];
        let free = |dock: Dock| beside.map(|screen| dock.is_free(screen, &beside, 2800));
        assert_eq!(free(RIGHT), [false, true]);
        assert_eq!(free(LEFT), [true, false]);
        // One over the other: both sides of both are free.
        let over = [area(0, 0, 1600, 900), area(0, 900, 1600, 900)];
        assert!(over.iter().all(|&screen| RIGHT.is_free(screen, &over, 1600) && LEFT.is_free(screen, &over, 1600)));
        // Of the ones that are in part side by side, always one is free.
        let stairs = [area(0, 500, 1000, 800), area(1000, 0, 1000, 800), area(2000, 900, 500, 500)];
        for dock in [LEFT, RIGHT] {
            assert!(stairs.iter().any(|&screen| dock.is_free(screen, &stairs, 2500)));
        }
        // A mirrored one is the same.
        assert!(RIGHT.is_free(beside[0], &[beside[0], beside[0]], 1600));
    }
}
