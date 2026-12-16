mod conformance {
    mod clock {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, OnceLock, Weak};

        use tod_core::ports::clock::{Clock, conformance};
        use tod_core::records::Timestamp;
        use tod_host_os::OsClock;

        #[test]
        fn the_system_clock_passes_the_suite() {
            conformance(&OsClock::system());
        }

        #[test]
        fn a_source_stepped_back_reads_the_last_reading() {
            let reads = Arc::new(AtomicU64::new(0));
            let steps = [10, 9, 12];
            let seen = Arc::clone(&reads);
            let clock = OsClock::new(move || {
                let at = seen.fetch_add(1, Ordering::SeqCst);
                Timestamp::from_millis(steps[usize::try_from(at).expect("an index")])
            });
            let read: Vec<u64> = (0..3).map(|_| clock.now().as_millis()).collect();
            assert_eq!(read, [10, 10, 12]);
            assert_eq!(
                reads.load(Ordering::SeqCst),
                3,
                "each reading reads the source"
            );
        }

        #[test]
        fn a_source_that_reads_the_clock_again_answers_the_greatest_reading() {
            let slot: Arc<OnceLock<Weak<OsClock>>> = Arc::new(OnceLock::new());
            let (inner, reads) = (Arc::clone(&slot), AtomicU64::new(0));
            let clock = Arc::new(OsClock::new(move || {
                if reads.fetch_add(1, Ordering::SeqCst) > 0 {
                    return Timestamp::from_millis(12);
                }
                let clock = inner.get().and_then(Weak::upgrade).expect("the clock");
                assert_eq!(clock.now().as_millis(), 12);
                Timestamp::from_millis(10)
            }));
            slot.set(Arc::downgrade(&clock)).expect("the slot is empty");
            assert_eq!(clock.now().as_millis(), 12);
        }

        #[test]
        fn a_source_that_goes_back_passes_the_suite() {
            let next = AtomicU64::new(1_000);
            let clock =
                OsClock::new(move || Timestamp::from_millis(next.fetch_sub(1, Ordering::SeqCst)));
            conformance(&clock);
            assert_eq!(clock.now().as_millis(), 1_000);
        }
    }

    mod entropy {
        use std::any::Any;
        use std::io::{self, Cursor, Read};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        use tod_core::ports::entropy::{Entropy, conformance};
        use tod_host_os::{OsEntropy, SHORT_READ};

        fn counted(from: usize) -> u128 {
            u128::from_le_bytes(std::array::from_fn(|at| {
                u8::try_from(from + at).expect("a byte")
            }))
        }

        #[test]
        fn the_random_device_passes_the_suite() {
            let entropy = OsEntropy::system().expect("the random device opens");
            conformance(&entropy, None);
        }

        #[test]
        fn a_draw_is_sixteen_bytes_of_the_device_in_order() {
            let entropy = OsEntropy::new(Cursor::new((1..=32).collect::<Vec<u8>>()));
            assert_eq!(
                [entropy.next_u128(), entropy.next_u128()],
                [counted(1), counted(17)]
            );
        }

        #[test]
        fn a_device_that_gives_one_byte_a_read_fills_the_draw() {
            struct Trickle(u8);
            impl Read for Trickle {
                fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                    self.0 += 1;
                    out[0] = self.0;
                    Ok(1)
                }
            }
            assert_eq!(OsEntropy::new(Trickle(0)).next_u128(), counted(1));
        }

        fn message(refused: &(dyn Any + Send)) -> Option<&str> {
            let owned = refused.downcast_ref::<String>().map(String::as_str);
            owned.or_else(|| refused.downcast_ref::<&str>().copied())
        }

        fn short(entropy: &OsEntropy) {
            let refused = catch_unwind(AssertUnwindSafe(|| entropy.next_u128()))
                .expect_err("a short read panics");
            assert_eq!(message(&*refused), Some(SHORT_READ));
        }

        #[test]
        fn a_device_that_ends_after_fifteen_bytes_panics() {
            short(&OsEntropy::new(Cursor::new(vec![7; 15])));
        }

        /// Device failures after 0 or 5 bytes trigger the same panic message.
        #[test]
        fn a_device_that_fails_panics() {
            struct Failing(usize);
            impl Read for Failing {
                fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                    if self.0 == 0 {
                        return Err(io::ErrorKind::Other.into());
                    }
                    let given = self.0.min(out.len());
                    out[..given].fill(3);
                    self.0 -= given;
                    Ok(given)
                }
            }
            for bytes in [0, 5] {
                short(&OsEntropy::new(Failing(bytes)));
            }
        }
    }
}
