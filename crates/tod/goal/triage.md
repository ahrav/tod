# Triage one failure of a simulation

Host code started this session because a failure arrived that has no stored report. Decide whether it deserves a
private report. You are handed no record of the failure, and the working directory starts empty. Before you end your
turn, write your decision into the file `result.json` in the working directory. The file holds one JSON object in one
of these three forms, or in the form of a `replay` below, with no other member and no text around it:

{"act":"new"}
{"act":"new","cause":"<text>"}
{"act":"quiet"}

- `new` asks for one private report of the failure. Where you cannot decide, choose `new`.
- `quiet` asks for no report. Choose it only where you are sure that nothing should be done. It takes no reason.
- `{"act":"replay"}` decides nothing yet. It asks host code to run the failing build once at the failing seed, and a fresh
  session decides behind the result. Where the run fails again, host code states that in the report. A failure gets one
  such run: a second `replay` is discarded.
- `cause` stands beside `new` alone. It is the cause that you suspect, and the report labels it as your claim. Add it
  only where you have a ground for it. It is 1 to 4,096 bytes of UTF-8 text with no control character but a line feed
  and a tab, which JSON writes as `\n` and `\t`. Put no password, key, token or personal data into it.

State nothing as observed or as reproduced: host code writes what was observed into the report. Write no report
yourself and send nothing anywhere. A file outside these forms is discarded, and the failure is judged again from
the start.
