# The interval's arithmetic, its draw order and its union
Area: Eval rig

Ticket 230 is ticket 2 of the specification of the eval and replay rig in its first form (#212). It fills
`crates/tod-sim/src/eval/interval.rs` with the interval of a pass rate, the three rules that read an interval
and the paired counts of two versions, and this entry records the specification's decisions D10, D11 and D12
and its form F3 for that module, as one list.

- **Integers alone.** A bound is parts per million in a `u32`, the lower end rounded down and the upper end
  rounded up, so each rule errs toward no decision. A rate is its two counts, and a threshold enters in whole
  parts per million. Counts are `u64` and products `u128`. Every function of the module computes in integers,
  and its source holds no float type, comments included. Callers read the inclusive ends through `lower()` and
  `upper()`. `Interval::new` admits supplied bounds only when `lower <= upper <= 1000000`, so the three rules
  can rely on that ordering for caller-supplied intervals as well as computed ones.
- **The Wilson interval of one case.** `wilson(k, n)` is the uncorrected Wilson score interval of `k` passes of
  `n` runs at z = 1.96 = 49/25, so z squared is `c / d` with `c = 2401` and `d = 625`. For `k` passes of
  `n = N*r` runs over a sample of `N` (one case over its runs: `N = n`, `r = 1`): `centre = N*(2*k*d +
  c*r)*10^6`; `square = c*N*(4*k*(n - k)*d + c*n*r)*10^12`; `whole = 2*n*(N*d + c)`; `root` is the least
  integer whose square is at least `square`, the floor `u128::isqrt` plus one where that floor's square falls
  short; `lower = (centre - root) / whole` rounded down and `upper = (centre + root) / whole` rounded up. The
  products stay inside `u128` for every admitted count, since `n` is at most 1,000,000.
- **The refusals.** Each interval function returns no interval, before any draw, for no run, more passes than
  runs, more than 1,000,000 runs in all (`n = N*r`), no case, a case of no run, and two cases of unequal run
  counts. The bootstrap's shape check runs ahead of its first draw, so a suite of 1,000,001 cases of one run
  returns at once.
- **The bootstrap and its draw order.** For `N` cases of `r` runs each, in the order the caller hands them: one
  generator, `InMemoryEntropy::new(seed)`, built inside the call from the seed as it is, with no named stream,
  so one generator serves one interval and none lives from one interval to the next. Each draw is one call of
  `seed::below`, which takes one value of the generator at a bound of 1 too, and its value becomes an index by
  `seed::index`. For each of 999 resamples, `N` times: draw a case below `N`, then draw `r` runs below `r` and
  count the passes of those runs of that case, before the next case is drawn. The 999 counts sorted ascending
  are `s[0]` to `s[998]`; `lower = s[24]*10^6 / (N*r)` rounded down and `upper = s[974]*10^6 / (N*r)` rounded
  up. One function, `places`, picks the two places, and the bootstrap calls it.
- **999 is a constant.** `RESAMPLES` is 999 and no parameter, since the two places 24 and 974 are the 2.5th and
  the 97.5th percentile of 999 sorted counts and are defined for 999 alone.
- **The seed is fixed before a report.** The bootstrap's ends carry the spread of 999 resamples and move with
  the seed: flat-20-of-40 reads [325000, 650000] at seed 0 and [350000, 650000] at seed 7, so a threshold of
  340000 reads not met at the one and met at the other. The seed is a field of the design, set before a report
  is computed, and a report is computed once at that seed.
- **The union (D12).** `suite` returns the least interval that holds the bootstrap interval and the Wilson
  interval at the suite's rate with its count of cases as the sample size: the smaller of the two lower ends
  and the larger of the two upper ends. The bootstrap alone has zero width where every run agrees, the fault
  the cited study names in the usual interval; under the union 73 all-pass cases of one run are needed to meet
  a threshold of 0.95 (72 give a lower end of 949347 parts, 73 give 950006).
- **The three rules (D11).** A threshold is met where `lower >= threshold`. Two intervals differ where they
  share no point, so touching ends read as not different. A rate `passes` of `runs` is inside where
  `lower * runs <= passes * 10^6 <= upper * runs`, closed at both ends, with the rate compared as exact cross
  products. Over an absent interval the readings are not met, not different and inside. D11 states `inside`
  for a rate. Counts that state no rate, with more passes than runs, read inside every interval, as an absent
  interval does, so a caller's malformed counts err toward no decision; no run and no pass reads inside by
  the comparison itself.
- **The pairs (D11).** A pair is one case and one run index under both versions; a win is a fail under the
  current version and a pass under the candidate, a loss the reverse, and the sample size is the count of
  pairs. The pairs carry the ascending indexes of the recovered cases (those with a win) and of the regressed
  cases (those with a loss), each index at most once in each list. `pairs` matches cases by position, so the
  caller hands both versions' suites in one case order, and an index of either list is a case's zero-based
  position in that order. Unequal counts of cases, or of one case's runs, give no pairs.
- **The pinned values rest on two parts as they stand.** Every pinned bootstrap value of the module's unit
  tables rests on the core's generator (`InMemoryEntropy`, SplitMix64 with two steps for each 128-bit value)
  and on the draw below a bound (`seed::below`, the remainder of that value), as both stand at this ticket's
  base. A change to either is a change of the rig's pinned values, read and stated as one, and a pinned row
  that it moves is updated by the change that moves it.
- **What the interval claims.** A suite's interval describes how the pass rate of one split's replayable cases
  would vary if cases like these were drawn again, with the case as its unit. Its claim is bounded to cases
  like the split's: it states no spread of a version's runs at one attempt a case and no joint statement over
  several rows, and the unit tables pin its values while no test measures how often it holds a true rate.
  Where a case's runs disagree, the draw of runs inside each drawn case adds that case's run-to-run spread
  to a resample's count, and a percentile end can then stand further out than a draw of cases alone would
  give: `nested` at seed 0 reads [277777, 944445], and [277777, 888889] with its runs kept in place. At another
  suite or seed the two draws can give equal ends. Where a case's runs agree, as at one run a case, the inner
  draw adds no spread, though each inner draw still takes one value of the generator.
- **A suite's form.** `suite` and `pairs` take a suite as a slice of cases, each case an `AsRef<[bool]>` over
  its runs in order with `true` for a pass. The specification names no type for a suite, and this form is the
  module's choice: the report can hand vectors and the unit tables hand arrays, with no copy of either. For a
  suite of at most 1,000,000 cases, `suite` calls `as_ref` once on each case, holds the views in one list of
  slices, and computes the shape check, the pass count and every draw from that list; a suite of more cases
  returns no interval by its count, ahead of the list.
- **Sources.** The Wilson score interval: the NIST/SEMATECH e-Handbook of Statistical Methods, section 7.2.4.1
  (https://www.itl.nist.gov/div898/handbook/prc/section2/prc241.htm). The study at
  https://arxiv.org/abs/2605.08261 pairs Wilson intervals over runs with a bootstrap over the levels of a suite
  and names the zero width of the usual interval at a rate of 0 or 1; the union of the two intervals for a
  suite is this rig's decision D12. The module adds no dependency.
