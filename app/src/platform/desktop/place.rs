//! Where the small window goes: at a distance from the corner of the screen that it is
//! closest to, so it stays there when the screen or the window change their size.

/// Part of the desktop, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub fn common(self, other: Self) -> Option<Self> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (right, bottom) = ((self.x + self.width).min(other.x + other.width), (self.y + self.height).min(other.y + other.height));
        (right > x && bottom > y).then_some(Self { x, y, width: right - x, height: bottom - y })
    }

    fn size(self) -> i64 {
        i64::from(self.width) * i64::from(self.height)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// Of which screen, by its corner.
    screen: Option<(i32, i32)>,
    is_right: bool,
    is_bottom: bool,
    /// Distance to the sides.
    x: i32,
    y: i32,
}

impl Default for Place {
    fn default() -> Self {
        Self { screen: None, is_right: true, is_bottom: true, x: 16, y: 16 }
    }
}

impl Place {
    /// Of a window that is there. None if it is out of all the screens.
    pub fn of(window: Area, screens: &[Area]) -> Option<Self> {
        let shared = |screen: &Area| screen.common(window).map_or(0, Area::size);
        let screen = *screens.iter().max_by_key(|screen| shared(screen)).filter(|screen| shared(screen) > 0)?;
        let (left, top) = (window.x - screen.x, window.y - screen.y);
        let (right, bottom) = (screen.width - left - window.width, screen.height - top - window.height);
        let (is_right, is_bottom) = (right < left, bottom < top);
        Some(Self { screen: Some((screen.x, screen.y)), is_right, is_bottom, x: if is_right { right } else { left }, y: if is_bottom { bottom } else { top } })
    }

    /// Its new place if it was taken to another screen. None on its own one, or if that is gone.
    pub fn moved(self, window: Area, screens: &[Area]) -> Option<Self> {
        let own = self.screen.or_else(|| screens.first().map(|screen| (screen.x, screen.y)))?;
        let is_there = screens.iter().any(|screen| (screen.x, screen.y) == own);
        Self::of(window, screens).filter(|place| is_there && place.screen != Some(own))
    }

    /// Always inside a screen, the first one if its own is gone.
    pub fn find(self, width: i32, height: i32, screens: &[Area]) -> Option<(i32, i32)> {
        let screen = screens.iter().find(|screen| self.screen == Some((screen.x, screen.y))).or(screens.first())?;
        let along = |is_end: bool, distance: i32, whole: i32, size: i32| if is_end { whole - size - distance } else { distance }.clamp(0, (whole - size).max(0));
        Some((screen.x + along(self.is_right, self.x, screen.width, width), screen.y + along(self.is_bottom, self.y, screen.height, height)))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let numbers: Vec<i32> = text.split(',').map(|number| number.parse().ok().filter(|number: &i32| number.abs() < 100_000)).collect::<Option<_>>()?;
        let &[screen_x, screen_y, is_right, is_bottom, x, y] = &*numbers else { return None };
        Some(Self { screen: Some((screen_x, screen_y)), is_right: is_right != 0, is_bottom: is_bottom != 0, x, y })
    }

    pub fn text(self) -> String {
        let (screen_x, screen_y) = self.screen.unwrap_or_default();
        format!("{screen_x},{screen_y},{},{},{},{}", i32::from(self.is_right), i32::from(self.is_bottom), self.x, self.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area { x, y, width, height }
    }
    const SCREENS: [Area; 2] = [area(0, 30, 1920, 1050), area(1920, 0, 1280, 1024)];

    #[test]
    fn starts_in_the_corner() {
        assert_eq!(Place::default().find(200, 100, &SCREENS), Some((1704, 964)));
        assert_eq!(Place::default().find(200, 100, &[]), None);
    }

    #[test]
    fn goes_back_to_where_it_was() {
        for (x, y) in [(50, 40), (1700, 900), (1930, 5), (3000, 900), (0, 30)] {
            let place = Place::of(area(x, y, 200, 100), &SCREENS).unwrap();
            assert_eq!(place.find(200, 100, &SCREENS), Some((x, y)));
            assert_eq!(Place::parse(&place.text()), Some(place));
        }
    }

    #[test]
    fn grows_away_from_its_corner() {
        let place = Place::of(area(1700, 960, 200, 100), &SCREENS).unwrap();
        assert_eq!(place.find(200, 160, &SCREENS), Some((1700, 900)));
        let place = Place::of(area(20, 50, 200, 100), &SCREENS).unwrap();
        assert_eq!(place.find(200, 160, &SCREENS), Some((20, 50)));
    }

    #[test]
    fn stays_visible_when_the_screens_change() {
        let place = Place::of(area(3000, 900, 200, 100), &SCREENS).unwrap();
        assert_eq!(place.find(200, 100, &[area(0, 0, 800, 600)]), Some((600, 476)));
        // Closer to the top and the right, by little.
        let far = Place::of(area(900, 500, 200, 100), &SCREENS).unwrap();
        assert_eq!(far.find(200, 100, &[area(0, 0, 640, 480)]), Some((0, 380)));
        // Half out, and larger than the screen.
        let half = Place::of(area(-150, 40, 200, 100), &SCREENS).unwrap();
        assert_eq!(half.find(200, 100, &SCREENS), Some((0, 40)));
        assert_eq!(Place::default().find(200, 900, &[area(0, 0, 100, 100)]), Some((0, 0)));
        assert_eq!(Place::of(area(9000, 9000, 200, 100), &SCREENS), None);
    }

    #[test]
    fn follows_the_user_to_another_screen() {
        // It is larger there, since that screen has another scale.
        let place = Place::of(area(1700, 900, 246, 200), &SCREENS).unwrap();
        let there = area(2100, 300, 308, 250);
        let moved = place.moved(there, &SCREENS).unwrap();
        assert_eq!(moved.find(308, 250, &SCREENS), Some((2100, 300)));
        assert_eq!(Place::default().moved(there, &SCREENS), Some(moved));
        // Its own screen has another scale now, or is gone and the desktop moved the window.
        assert_eq!(place.moved(area(1600, 850, 308, 250), &SCREENS), None);
        assert_eq!(moved.moved(area(900, 300, 246, 200), &SCREENS[..1]), None);
        assert_eq!(moved.find(246, 200, &SCREENS[..1]), Some((180, 330)));
    }

    #[test]
    fn works_to_the_left_of_the_first_screen() {
        let screens = [area(0, 0, 1920, 1032), area(-2560, 0, 2560, 1392)];
        let place = Place::of(area(-1900, 800, 369, 300), &screens).unwrap();
        assert_eq!(place.find(369, 300, &screens), Some((-1900, 800)));
        assert_eq!(Place::parse(&place.text()), Some(place));
        let (x, y) = place.find(246, 200, &screens[..1]).unwrap();
        assert!(x >= 0 && y >= 0 && x + 246 <= 1920 && y + 200 <= 1032);
    }

    #[test]
    fn does_not_trust_the_settings() {
        for text in ["", "1,2", "1,2,3,4,5,x", "0,0,1,1,999999999,0", "0,0,1,1,1,1,1"] {
            assert_eq!(Place::parse(text), None, "{text}");
        }
    }
}
