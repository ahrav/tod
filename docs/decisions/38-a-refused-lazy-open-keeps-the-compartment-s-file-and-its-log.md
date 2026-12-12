# A refused lazy open keeps the compartment's file and its log
Area: Local blob store

Issue 38 asks that a refused compartment file keep its bytes. The lazy open turns off the checkpoint on close
of the connection it opened before the first check, as `adopt` does, and turns it back on at admission. At a
refusal it turns it back on only where the log reads absent or empty directly before the connection drops, so
the close, where it is the file's last, removes the empty log and index that the connection opened; otherwise
the refused connection closes with the file and its log as they were. Frames a peer commits between that read
and the close can be folded into the file: the read of the log's length and the close are two steps, and that
window is a stated limit of the blob store. Before this, a refusal such as `NewerLayout` on the last connection folded
committed frames into the file and removed its log. The acceptance case `refused_compartment_files` builds a
file whose log holds a newer layout's committed frame and compares the file and the log byte for byte directly
after each refused `adopt`, `get` and `put`. This replaces the first delta round's decline of C64, whose reason
rested on a sentence of issue 36 about the record store. The entry below replaces its rule at a refusal.
