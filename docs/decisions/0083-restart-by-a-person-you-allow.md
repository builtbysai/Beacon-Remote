# 0083: Restart by a person you allow

Status: accepted. The owner asked on December 26, 2026 for switches per person for the camera and for restarting. This is
the restart; it changes "only the owner" in [0043](0043-remote-restart.md).

## Decision

For a person who may control a computer, on the team or on one computer, the owner can also choose **Restart the computer**.

- **Off unless chosen,** also for people who already have access. The other tools
  ([0077](0077-permissions-per-person.md)) start without a limit; this one does not, because nobody but the owner had it before.
- **Only while they are connected and driving.** The request belongs to their open control connection. Someone who only
  watches, whose access ended, or whose connection belongs to an earlier share is refused.
- **Everything 0043 asks for still holds.** The computer must trust its owner with control and checks that itself, so a
  computer that asks for each connection cannot be restarted from afar. Windows counts down 30 seconds, says that a
  person the computer is shared with asked, and anyone there can cancel. At the end applications are closed, saved or not.
- **Recorded** in the owner's activity with the person's name.
- Changing it ends that person's open connections, as every change to their access does.

An older installation restarts too, but its message names the account owner.

## The camera

There is no switch for it, because there is nothing to withhold: only the owner's own connection can bring a camera
([0073](0073-viewer-camera-as-a-virtual-camera.md)). Offering it to other people would need the camera in the program that serves them, and
a question on the computer.
