# 0079: The relay is divided between the connections that use it

Status: accepted. On December 26, 2026 the owner asked for "adaptive relay speed based on connected devices".

## The gap

When two devices cannot reach each other directly, everything goes through Remote's relay. Coturn sets the full 4 MB/s
aside for every allocation, used or not, out of a total of 16 MB/s. So only four allocations fit, one connection takes up
to four while it looks for a path, and a second computer could be refused by a relay that is almost idle. The unattended
picture also never slowed down for a full path: only a person's shared session did.

## Decision

1. **The computer says which way its connection goes** (`route`), once a path is chosen and whenever that changes. Only the
   server sees it.
2. **The server divides 64 Mbit/s of pictures** between the unattended connections that go through the relay, and tells each
   computer its share (`bandwidth`) whenever that number changes. A share is at most 16 Mbit/s, the most any picture takes,
   and at least 1 Mbit/s. So up to four connections run at full speed.
3. **The computer keeps its picture within the share,** in the running encoder, without a new large keyframe. Within the
   share it gives way by 30% when more than 4% of the packets get lost or they arrive 150 ms later than at best, and comes
   back by 20% after six good seconds. A direct connection is not limited by a share, but since December 28 it gives way
   the same way when its own path shows trouble, from 16 Mbit/s down to 1, and the limit goes away once it is back at
   16 Mbit/s. On a good direct path nothing changes.
   Some content weighs more than its share even at the lowest quality; then pictures wait, so the share holds and the
   frame rate drops.
4. **More places, the same total.** Coturn admits 40 allocations, one per relay port. The total stays 16 MB/s and is now a
   limit on the relay's own network bridge, `beacon-remote-relay-limit.service`. View's relay is not touched.
5. The other half of the total is for what the division does not count: shared sessions (at most 6 Mbit/s each, with their
   own adaptation), files, sound and the camera.

## What it does not cover

- The server believes the computer's `route`. A computer that says nothing gets no share and is still held by coturn's
  4 MB/s and the total.
- Files, folders and the camera use what the path gives them. They slow down for loss by themselves.
- The relay may use a quarter of one processor. Whether that carries 128 Mbit/s has not been measured.
