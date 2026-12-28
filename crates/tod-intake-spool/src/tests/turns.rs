use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::Intake;

use super::unsynced::owned;
use super::{AFTER_METADATA, BASE, arrival, at, case, counted, other, pragma, short, source};
use crate::{FILE_NAME, Indexed, IntakeSpool, RELEASED, Share, sidecar};

const GUARD: Duration = Duration::from_secs(10);

pub(super) struct Call<T> {
    answer: Receiver<T>,
    thread: JoinHandle<()>,
}

impl<T> Call<T> {
    pub(super) fn within(self) -> T {
        let answer = self.answer.recv_timeout(GUARD);
        let answer = answer.expect("the call answers within the hang guard");
        self.thread.join().expect("the call's thread ends");
        answer
    }
}

pub(super) fn call<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> Call<T> {
    let (send, answer) = channel();
    let thread = std::thread::spawn(move || {
        let _ = send.send(body());
    });
    Call { answer, thread }
}

fn joined(dir: &Path, timeout: Duration) -> Arc<IntakeSpool> {
    let handle = IntakeSpool::open(dir).expect("a handle joins");
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .busy_timeout(timeout)
        .expect("set the busy timeout");
    Arc::new(handle)
}

fn patient(dir: &Path) -> Arc<IntakeSpool> {
    joined(dir, Duration::from_secs(3_600))
}

type Order = Arc<Mutex<Vec<&'static str>>>;

fn noted(dir: &Path, label: &'static str, order: &Order) -> Arc<IntakeSpool> {
    let (handle, order) = (patient(dir), Arc::clone(order));
    on_commit(&handle, move || {
        order.lock().expect("the order's lock").push(label);
    });
    handle
}

fn on_commit(handle: &IntakeSpool, mut hook: impl FnMut() + Send + 'static) {
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .commit_hook(Some(move || {
            hook();
            false
        }))
        .expect("install the commit hook");
}

fn park(handle: &IntakeSpool, order: &Order) -> (Receiver<()>, Sender<()>) {
    let (inside, held) = channel();
    let (release, go) = channel::<()>();
    let order = Arc::clone(order);
    on_commit(handle, move || {
        order.lock().expect("the order's lock").push("parked");
        inside.send(()).expect("the case waits for the commit");
        go.recv().expect("the case releases the commit");
    });
    (held, release)
}

fn append(handle: &Arc<IntakeSpool>, key: &'static str) -> Call<Result<u64, PortError>> {
    let handle = Arc::clone(handle);
    call(move || {
        let answer = handle.append(&source("producer"), &arrival(key));
        answer.map(|position| position.get() - BASE)
    })
}

fn ack(handle: &Arc<IntakeSpool>, through: u64) -> Call<Result<(), PortError>> {
    let handle = Arc::clone(handle);
    call(move || handle.ack(&source("producer"), at(BASE + through)))
}

fn elsewhere() -> ThreadId {
    let ended = std::thread::spawn(|| std::thread::current().id());
    ended.join().expect("a thread's id")
}

fn share(dir: &Path) -> Share {
    Share::take(&dir.join(FILE_NAME)).expect("a share of the file")
}

fn state(share: &Share) -> (Option<ThreadId>, Vec<ThreadId>, usize) {
    share.with(|entry| (entry.gate, entry.queue.clone(), entry.acks))
}

const IDLE: (Option<ThreadId>, Vec<ThreadId>, usize) = (None, Vec::new(), 0);

fn seen(share: &Share, read: impl Fn(&mut Indexed) -> bool) {
    let started = Instant::now();
    while !share.with(&read) {
        assert!(started.elapsed() < GUARD, "no read within the hang guard");
        std::thread::yield_now();
    }
}

/// Nextest isolates each case in its own process. In a shared process, `Gate::drop` in another case calls
/// `RELEASED.notify_all` when it releases the calling thread's gate, which can wake the waiting acknowledgement early.
fn free_with_no_wake_behind_a_waiting_ack(share: &Share) {
    seen(share, |entry| {
        entry.acks == 1 && entry.gate.take().is_some()
    });
}

fn busy<T>() -> Result<T, PortError> {
    let text = "begin the write failed with code 5";
    Err(PortError::new(PortErrorKind::Unavailable, text))
}

fn taken(order: &Order) -> Vec<&'static str> {
    order.lock().expect("the order's lock").clone()
}

#[test]
fn an_append_behind_an_earlier_asker_answers_busy_at_its_timeout_and_leaves_the_queue_as_it_stood()
{
    let mut case = case("gate-behind-asker");
    let (dir, owner) = owned(&mut case);
    let handle = Arc::new(short(&dir));
    let (share, planted) = (share(&dir), elsewhere());
    share.with(|entry| entry.queue.push(planted));
    assert_eq!(
        (
            append(&handle, "a").within(),
            handle.is_dead(),
            state(&share)
        ),
        (busy(), false, (None, vec![planted], 0)),
        "the append answers busy with its handle kept, the gate free and the earlier asker in the queue"
    );
    assert_eq!(
        pragma(&handle, "busy_timeout"),
        20,
        "the handle keeps its busy timeout behind the busy answer at the gate"
    );
    share.with(|entry| entry.queue.clear());
    assert_eq!(
        (append(&handle, "a").within(), state(&share)),
        (Ok(1), IDLE),
        "behind the earlier asker's leave the append takes the gate and gives it back"
    );
    drop((share, handle, owner));
    case.remove();
}

#[test]
fn an_append_behind_an_earlier_asker_answers_busy_at_its_timeout_through_every_wake() {
    let mut case = case("gate-behind-asker-woken");
    let (dir, owner) = owned(&mut case);
    let handle = Arc::new(short(&dir));
    let (share, planted) = (share(&dir), elsewhere());
    share.with(|entry| entry.queue.push(planted));
    let ended = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&ended);
    let waking = call(move || {
        while !stop.load(Ordering::Relaxed) {
            RELEASED.notify_all();
            std::thread::yield_now();
        }
    });
    let asked = append(&handle, "a");
    let answer = asked.answer.recv_timeout(GUARD);
    ended.store(true, Ordering::Relaxed);
    waking.within();
    assert_eq!(
        (answer, state(&share)),
        (Ok(busy()), (None, vec![planted], 0)),
        "wakes that arrive without pause restart no clock: the append answers busy at its own timeout and \
         leaves the queue"
    );
    asked.thread.join().expect("the call's thread ends");
    drop((share, handle, owner));
    case.remove();
}

#[test]
fn an_append_that_waits_goes_on_where_the_gate_s_holder_unwinds() {
    const CUT: &str = "planted inside the holder's write";
    let mut case = case("gate-unwound");
    let (dir, owner) = owned(&mut case);
    let (holder, asker, share) = (patient(&dir), patient(&dir), share(&dir));
    let (inside, held) = channel();
    let (release, go) = channel::<()>();
    let log = sidecar(&holder.path, "-wal");
    let holding = call(move || {
        AFTER_METADATA.set(Some((
            log,
            Box::new(move || {
                inside.send(()).expect("the case waits for the write");
                go.recv().expect("the case releases the write");
                resume_unwind(Box::new(CUT))
            }),
        )));
        let write = || holder.append(&source("producer"), &arrival("cut"));
        let unwound = catch_unwind(AssertUnwindSafe(write));
        unwound.map_err(|fault| fault.downcast_ref::<&str>().copied())
    });
    held.recv_timeout(GUARD)
        .expect("the holder is inside its write");
    let waiting = append(&asker, "a");
    seen(&share, |entry| entry.queue.len() == 1);
    release.send(()).expect("the holder goes on");
    assert_eq!(
        (holding.within(), waiting.within(), state(&share)),
        (Err(Some(CUT)), Ok(1), IDLE),
        "the holder unwinds, the waiting append goes through, and the gate and the queue read empty"
    );
    drop((share, asker, owner));
    case.remove();
}

#[test]
fn a_zero_timeout_at_a_gate_that_no_thread_gives_back_answers_busy_and_queues_nothing() {
    let mut case = case("gate-zero");
    let (dir, owner) = owned(&mut case);
    let handle = joined(&dir, Duration::ZERO);
    let (share, holder) = (share(&dir), elsewhere());
    share.with(|entry| entry.gate = Some(holder));
    assert_eq!(
        (
            append(&handle, "a").within(),
            handle.is_dead(),
            state(&share)
        ),
        (busy(), false, (Some(holder), Vec::new(), 0)),
        "the append answers busy with its handle kept, the gate held and the queue empty"
    );
    drop((share, handle, owner));
    case.remove();
}

#[test]
fn a_waiting_ack_takes_the_first_release_and_the_appends_follow_in_the_order_they_asked() {
    let mut case = case("gate-order");
    let (dir, owner) = owned(&mut case);
    let (order, share) = (Order::default(), share(&dir));
    let holder = patient(&dir);
    let (held, release) = park(&holder, &order);
    let acking = noted(&dir, "ack", &order);
    let [ahead, first, second, third] =
        ["ahead", "first", "second", "third"].map(|label| (label, noted(&dir, label, &order)));
    let parked = append(&holder, "parked");
    held.recv_timeout(GUARD)
        .expect("the holder is inside its commit");
    let ask = |(label, handle): &(&'static str, Arc<IntakeSpool>), queued| {
        let asked = append(handle, label);
        seen(&share, |entry| entry.queue.len() == queued);
        asked
    };
    let early = ask(&ahead, 1);
    let acked = ack(&acking, 1);
    seen(&share, |entry| entry.acks == 1);
    let behind = [ask(&first, 2), ask(&second, 3), ask(&third, 4)];
    release.send(()).expect("the holder goes on");
    assert_eq!(
        (parked.within(), acked.within(), early.within()),
        (Ok(1), Ok(()), Ok(2)),
        "the parked append, the acknowledgement through its position, and the append that asked ahead of it"
    );
    assert_eq!(
        behind.map(Call::within),
        [Ok(3), Ok(4), Ok(5)],
        "the appends that asked behind the acknowledgement take their positions in the order of asking"
    );
    assert_eq!(
        (taken(&order), state(&share)),
        (
            vec!["parked", "ack", "ahead", "first", "second", "third"],
            IDLE
        ),
        "the commits in their order: the acknowledgement at the first release, ahead of every append that waits"
    );
    drop((share, holder, acking, ahead, first, second, third, owner));
    case.remove();
}

#[test]
fn a_waiting_ack_goes_on_at_a_release_that_no_append_waits_for() {
    let mut case = case("gate-ack-alone");
    let (dir, owner) = owned(&mut case);
    let (order, share) = (Order::default(), share(&dir));
    let (holder, acking) = (patient(&dir), patient(&dir));
    let (held, release) = park(&holder, &order);
    let parked = append(&holder, "parked");
    held.recv_timeout(GUARD)
        .expect("the holder is inside its commit");
    let acked = ack(&acking, 1);
    seen(&share, |entry| entry.acks == 1);
    release.send(()).expect("the holder goes on");
    assert_eq!(
        (parked.within(), acked.within(), state(&share)),
        (Ok(1), Ok(()), IDLE),
        "the release wakes the acknowledgement, and the gate reads free with no waiter"
    );
    drop((share, holder, acking, owner));
    case.remove();
}

#[test]
fn an_ack_whose_time_has_passed_takes_a_free_gate_and_answers_busy_at_a_held_one() {
    let mut case = case("gate-ack-late");
    let (dir, owner) = owned(&mut case);
    for key in ["a", "b"] {
        owner
            .append(&source("producer"), &arrival(key))
            .expect("append");
    }
    let (zero, second) = (
        joined(&dir, Duration::ZERO),
        joined(&dir, Duration::from_secs(3)),
    );
    let (share, planted) = (share(&dir), elsewhere());
    share.with(|entry| entry.queue.push(planted));
    assert_eq!(
        (ack(&zero, 1).within(), state(&share)),
        (Ok(()), (None, vec![planted], 0)),
        "a zero timeout at a free gate with an append in the queue"
    );
    share.with(|entry| {
        entry.queue.clear();
        entry.gate = Some(planted);
    });
    assert_eq!(
        (
            ack(&zero, 2).within(),
            zero.is_dead(),
            pragma(&zero, "synchronous"),
            state(&share)
        ),
        (busy(), false, 2, (Some(planted), Vec::new(), 0)),
        "a zero timeout at a held gate keeps its handle, at the level FULL, and leaves no waiter"
    );
    let waiting = ack(&second, 2);
    free_with_no_wake_behind_a_waiting_ack(&share);
    assert_eq!(
        (waiting.within(), state(&share)),
        (Ok(()), IDLE),
        "a gate freed with no wake: the acknowledgement takes it at its timeout"
    );
    drop((share, zero, second, owner));
    case.remove();
}

#[test]
fn an_ack_waits_at_no_gate_that_it_finds_free() {
    let mut case = case("gate-ack-free");
    let (dir, owner) = owned(&mut case);
    let (producer, kernel) = (patient(&dir), patient(&dir));
    let ended = Arc::new(AtomicBool::new(false));
    let (entry, stop) = (share(&dir), Arc::clone(&ended));
    let (began, first) = channel();
    let reading = call(move || {
        let mut waited = entry.with(|entry| entry.acks > 0);
        began.send(()).expect("the case waits for the first read");
        while !stop.load(Ordering::Relaxed) {
            waited |= entry.with(|entry| entry.acks > 0);
        }
        waited
    });
    first.recv_timeout(GUARD).expect("a first read");
    let writing = call(move || {
        let name = source("producer");
        (1..=20).try_for_each(|count| {
            producer.append(&name, &arrival("a"))?;
            kernel.ack(&name, at(BASE + count))
        })
    });
    let written = writing.within();
    ended.store(true, Ordering::Relaxed);
    assert_eq!(
        (written, reading.within()),
        (Ok(()), false),
        "twenty appends and acknowledgements of one thread, and no read of the entry shows a waiter"
    );
    drop(owner);
    case.remove();
}

#[test]
fn an_append_that_finds_the_gate_free_stands_back_for_a_waiting_ack() {
    let mut case = case("gate-stands-back");
    let (dir, owner) = owned(&mut case);
    let name = source("producer");
    owner.append(&name, &arrival("a")).expect("append");
    let (order, share) = (Order::default(), share(&dir));
    let (acking, producer) = (noted(&dir, "ack", &order), noted(&dir, "append", &order));
    let holder = elsewhere();
    share.with(|entry| entry.gate = Some(holder));
    let acked = ack(&acking, 1);
    free_with_no_wake_behind_a_waiting_ack(&share);
    let appended = append(&producer, "b");
    seen(&share, |entry| {
        entry.gate.is_none() && entry.queue.len() == 1 && entry.acks == 1
    });
    RELEASED.notify_all();
    assert_eq!(
        (acked.within(), appended.within()),
        (Ok(()), Ok(2)),
        "the acknowledgement and the append that stood back for it"
    );
    assert_eq!(
        (taken(&order), state(&share)),
        (vec!["ack", "append"], IDLE),
        "the acknowledgement commits ahead of the append, and the gate reads free with no waiter"
    );
    drop((share, acking, producer, owner));
    case.remove();
}

#[test]
fn an_append_that_stands_back_takes_the_free_gate_at_its_timeout() {
    let mut case = case("gate-stands-back-late");
    let (dir, owner) = owned(&mut case);
    let name = source("producer");
    owner.append(&name, &arrival("a")).expect("append");
    let share = share(&dir);
    let (acking, producer) = (patient(&dir), Arc::new(short(&dir)));
    let holder = elsewhere();
    share.with(|entry| entry.gate = Some(holder));
    let acked = ack(&acking, 1);
    free_with_no_wake_behind_a_waiting_ack(&share);
    assert_eq!(
        (
            append(&producer, "b").within(),
            acked.within(),
            state(&share)
        ),
        (Ok(2), Ok(()), IDLE),
        "the append takes the gate at its timeout, and its release wakes the acknowledgement"
    );
    drop((share, acking, producer, owner));
    case.remove();
}

#[test]
fn two_waiting_acks_each_take_a_release() {
    let mut case = case("gate-two-acks");
    let (dir, owner) = owned(&mut case);
    let share = share(&dir);
    let [holder, first, second] = [(); 3].map(|()| patient(&dir));
    let (held, release) = park(&holder, &Order::default());
    let parked = append(&holder, "parked");
    held.recv_timeout(GUARD)
        .expect("the holder is inside its commit");
    let acked = [ack(&first, 1), ack(&second, 1)];
    seen(&share, |entry| entry.acks == 2);
    release.send(()).expect("the holder goes on");
    assert_eq!(
        (parked.within(), acked.map(Call::within), state(&share)),
        (Ok(1), [Ok(()), Ok(())], IDLE),
        "one acknowledgement takes the holder's release and the other the next"
    );
    drop((share, holder, first, second, owner));
    case.remove();
}

#[test]
fn an_ack_that_answers_busy_at_a_held_gate_leaves_the_other_waiting_ack_counted() {
    let mut case = case("gate-two-acks-one-late");
    let (dir, owner) = owned(&mut case);
    owner
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    let (waiting, late) = (patient(&dir), joined(&dir, Duration::ZERO));
    let (share, holder) = (share(&dir), elsewhere());
    share.with(|entry| entry.gate = Some(holder));
    let acked = ack(&waiting, 1);
    seen(&share, |entry| entry.acks == 1);
    assert_eq!(
        (ack(&late, 1).within(), state(&share)),
        (busy(), (Some(holder), Vec::new(), 1)),
        "the acknowledgement whose time has passed answers busy and takes itself alone off the count"
    );
    share.with(|entry| entry.gate = None);
    RELEASED.notify_all();
    assert_eq!(
        (acked.within(), state(&share)),
        (Ok(()), IDLE),
        "woken at the freed gate, the acknowledgement that waited takes it and leaves no waiter"
    );
    drop((share, waiting, late, owner));
    case.remove();
}

#[test]
fn an_append_whose_time_passed_at_the_gate_tries_the_engine_s_lock_once() {
    let mut case = case("gate-one-clock");
    let (dir, owner) = owned(&mut case);
    let (handle, statements) = counted(&dir, Duration::from_millis(20));
    let (handle, share) = (Arc::new(handle), share(&dir));
    share.with(|entry| entry.acks = 1);
    let lock = other(&dir, Duration::from_secs(5));
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let answer = append(&handle, "a").within();
    let begins = statements.begins.load(Ordering::Relaxed);
    assert_eq!(
        (answer, begins, handle.is_dead(), state(&share)),
        (busy(), 1, false, (None, Vec::new(), 1)),
        "the wait at the gate and the tries on the engine's lock share one timeout"
    );
    lock.execute_batch("ROLLBACK").expect("release the lock");
    drop((lock, share, handle, owner));
    case.remove();
}

fn closing(handle: &IntakeSpool) -> (Receiver<()>, Sender<()>) {
    let (inside, held) = channel();
    let (release, go) = channel::<()>();
    let go = Mutex::new(go);
    let parked = super::AtClose(move || {
        if inside.send(()).is_ok() {
            let _ = go.lock().map(|go| go.recv());
        }
    });
    let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8;
    handle
        .lock()
        .as_ref()
        .expect("a live connection")
        .create_scalar_function("spool_test_parked_close", 0, flags, move |_| {
            let _ = &parked;
            Ok(0_i64)
        })
        .expect("make the function that the close frees");
    (held, release)
}

#[test]
fn a_question_inside_the_close_of_a_handle_s_connection_reads_false_and_true_behind_the_call() {
    let mut case = case("gate-dead-inside-close");
    let (dir, owner) = owned(&mut case);
    let handle = patient(&dir);
    handle
        .lock()
        .as_mut()
        .expect("a live connection")
        .commit_hook(Some(|| true))
        .expect("install the commit hook that refuses");
    let (held, release) = closing(&handle);
    let refused = append(&handle, "refused");
    held.recv_timeout(GUARD)
        .expect("the call is inside the close of its connection");
    let during = handle.is_dead();
    release.send(()).expect("the close goes on");
    let answer = refused.within().map_err(|error| error.kind());
    assert_eq!(
        (during, answer, handle.is_dead()),
        (false, Err(PortErrorKind::OutcomeUnknown), true),
        "the handle's flag is stored behind the close: false inside the call and true behind its return"
    );
    drop((handle, owner));
    case.remove();
}

#[test]
fn a_question_inside_the_call_whose_fault_marks_the_file_reads_true_on_each_handle() {
    let mut case = case("gate-dead-from-the-mark");
    let (dir, owner) = owned(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        owner.append(&name, &arrival(key)).expect("append");
    }
    owner
        .ack(&name, at(BASE + 1))
        .expect("the lowered acknowledgement");
    let mut marking = IntakeSpool::open(&dir).expect("a handle joins");
    let fault = || rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_FSYNC);
    let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8;
    marking
        .lock()
        .as_ref()
        .expect("a live connection")
        .create_scalar_function("spool_test_fail", 0, flags, move |_| {
            Err::<i64, _>(rusqlite::Error::SqliteFailure(fault(), None))
        })
        .expect("register the failing function");
    marking.commit_sql = "SELECT spool_test_fail()";
    let (held, release) = closing(&marking);
    let (marking, peer) = (Arc::new(marking), patient(&dir));
    let failed = append(&marking, "c");
    held.recv_timeout(GUARD)
        .expect("the call is inside the close of its connection");
    let during = (marking.is_dead(), peer.is_dead());
    release.send(()).expect("the close goes on");
    let answer = failed.within().map_err(|error| error.kind());
    assert_eq!(
        (during, answer, marking.is_dead(), peer.is_dead()),
        ((true, true), Err(PortErrorKind::OutcomeUnknown), true, true),
        "the file's flag stands from the mark: each handle reads true inside the call that marked the file"
    );
    drop((marking, peer, owner));
    case.remove();
}

#[test]
fn a_last_close_whose_sync_fails_and_whose_restore_is_refused_leaves_the_file_s_flag_standing() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    fn refused(_: &std::fs::File) -> std::io::Result<()> {
        Err(std::io::Error::other("a refused sync"))
    }
    let mut case = case("gate-flag-behind-a-second-mark");
    let (dir, mut owner) = owned(&mut case);
    let name = source("producer");
    for key in ["a", "b"] {
        owner.append(&name, &arrival(key)).expect("append");
    }
    owner
        .ack(&name, at(BASE + 1))
        .expect("the lowered acknowledgement");
    let seen = Arc::new(Mutex::new(None));
    let (inside, spool_dir, truncate) = (Arc::clone(&seen), dir.clone(), owner.truncate_sql);
    let trace = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event
            && statement.sql() == truncate
        {
            *inside.lock().expect("the record's lock") = Some(IntakeSpool::open(&spool_dir));
        }
    };
    owner
        .lock()
        .as_mut()
        .expect("a live connection")
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(trace))
        .expect("install the trace");
    let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counter = Arc::clone(&reads);
    owner
        .lock()
        .as_mut()
        .expect("a live connection")
        .authorizer(Some(move |context: AuthContext<'_>| match context.action {
            AuthAction::Pragma { pragma_name, .. }
                if pragma_name.eq_ignore_ascii_case("busy_timeout")
                    && counter.fetch_add(1, Ordering::Relaxed) == 1 =>
            {
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }))
        .expect("install the authorizer");
    owner.log_sync = refused;
    drop(owner);
    let found = seen.lock().expect("the record's lock").take();
    let joined = found.expect("the last close ran its checkpoint");
    let joined = joined.expect("a plain open joins inside the close");
    let marked = share(&dir).with(|entry| entry.faulted);
    assert_eq!(
        (reads.load(Ordering::Relaxed), marked, joined.is_dead()),
        (2, true, true),
        "the close's failed sync marks the lowered file, the refused restore of the busy timeout is no I/O \
         error, and the file's flag stands behind both for the handle that joined inside the close"
    );
    drop(joined);
    case.remove();
}

#[test]
fn a_waiting_ack_goes_on_where_the_gate_s_holder_unwinds_beside_a_waiting_append_and_alone() {
    const CUT: &str = "planted inside the holder's write";
    for row in ["beside-an-append", "alone"] {
        let mut case = case(&format!("gate-unwound-{row}"));
        let (dir, owner) = owned(&mut case);
        owner
            .append(&source("producer"), &arrival("a"))
            .expect("append");
        let (holder, asker, acking) = (patient(&dir), patient(&dir), patient(&dir));
        let share = share(&dir);
        let (inside, held) = channel();
        let (release, go) = channel::<()>();
        let log = sidecar(&holder.path, "-wal");
        let holding = call(move || {
            AFTER_METADATA.set(Some((
                log,
                Box::new(move || {
                    inside.send(()).expect("the case waits for the write");
                    go.recv().expect("the case releases the write");
                    resume_unwind(Box::new(CUT))
                }),
            )));
            let write = || holder.append(&source("producer"), &arrival("cut"));
            let unwound = catch_unwind(AssertUnwindSafe(write));
            unwound.map_err(|fault| fault.downcast_ref::<&str>().copied())
        });
        held.recv_timeout(GUARD)
            .expect("the holder is inside its write");
        let waiting = (row != "alone").then(|| {
            let waiting = append(&asker, "b");
            seen(&share, |entry| entry.queue.len() == 1);
            waiting
        });
        let acked = ack(&acking, 1);
        seen(&share, |entry| entry.acks == 1);
        release.send(()).expect("the holder goes on");
        assert_eq!(
            (
                holding.within(),
                acked.within(),
                waiting.map(Call::within),
                state(&share)
            ),
            (
                Err(Some(CUT)),
                Ok(()),
                (row != "alone").then_some(Ok(2)),
                IDLE
            ),
            "{row}: the holder unwinds, and its release wakes the acknowledgement and each append that stood back"
        );
        drop((share, asker, acking, owner));
        case.remove();
    }
}

#[test]
fn a_read_at_a_gate_that_no_thread_gives_back_answers_and_queues_nothing() {
    let mut case = case("gate-read");
    let (dir, owner) = owned(&mut case);
    owner
        .append(&source("producer"), &arrival("a"))
        .expect("append");
    let handle = joined(&dir, Duration::ZERO);
    let (share, holder) = (share(&dir), elsewhere());
    share.with(|entry| entry.gate = Some(holder));
    let reading = Arc::clone(&handle);
    let read = call(move || {
        let name = source("producer");
        let batch = reading.read(&name, tod_core::records::Position::START, 8);
        let count = batch.map(|batch| batch.arrivals().len());
        (count, reading.last(&name), reading.acked(&name))
    });
    assert_eq!(
        (read.within(), handle.is_dead(), state(&share)),
        (
            (Ok(1), Ok(at(BASE + 1)), Ok(at(BASE))),
            false,
            (Some(holder), Vec::new(), 0)
        ),
        "each read answers at the held gate, with the handle kept, the gate as planted and the queue empty"
    );
    drop((share, handle, owner));
    case.remove();
}
