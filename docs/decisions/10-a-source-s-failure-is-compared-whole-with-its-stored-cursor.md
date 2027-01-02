# A source's failure is compared whole with its stored cursor's
Area: Invariant tests

This entry amends "Every source's health is compared whole at every event". Its schedule, its readings and its
other checks stay. Two points change:

- **The failure is compared whole.** `Known` keeps whether a source holds a failure and the store time of that
  failure, and no kind. At every event, for every source and through both handles, `Sources::every_source_reads`
  compares the failure that the health answer reports, whole, with the failure stored in that source's cursor,
  read through the observer, and requires the stored failure's time to be the one `Known` holds, so the compared
  failure is present where the script made one and absent where it made none. The helper compared the failure by
  its time and its kind alone, so a kernel that reports a source's failure with another detail passed wherever
  no explicit comparison stood; `nightly` had none. The four explicit comparisons for the fixture source and
  `weekly` stay.
- **No name outside decision 10's list.** The health helper took the kind through
  `tod_core::port_error::PortErrorKind`, a name outside the closed list of names that the specification's
  decision 10 gives this file. The import and each use of it are gone; the refused call's assertion still
  compares the call's error with the exact refusal.
