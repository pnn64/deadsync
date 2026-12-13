
    pub struct Watch(InotifyWatch);
    impl Watch {
        pub fn open() -> Self {
            match InotifyWatch::new() {
                Some(watch) => Self(watch),
                None => std::process::abort(),
            }
        }
        pub fn pending(&self) -> bool {
            let mut n = 0i32;
            assert_eq!(unsafe { libc::ioctl(self.0.fd, libc::FIONREAD, &mut n) }, 0);
            n != 0
        }
        #[inline(never)]
        pub fn drain(&self) {
            self.0.drain();
        }
    }

    #[inline(never)]
    pub fn setup() {
        drop(std::hint::black_box(Watch::open()));
    }
    #[inline(never)]
    pub fn axis(file: &File) -> bool {
        axis_range(file, 0).is_some()
    }
    #[inline(never)]
    pub fn clock(file: &File) {
        configure_evdev_clock(file)
    }
    pub const REQUESTS: (u32, u32, u32) = (INOTIFY_MASK, EVIOCSCLOCKID as u32, eviocgabs(0) as u32);
