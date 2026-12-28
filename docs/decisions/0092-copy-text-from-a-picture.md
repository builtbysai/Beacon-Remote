# 0092: Copying text from a picture

Status: built December 28, 2026; not deployed. Waits for a test on a real phone.

## Decision

- The Android app gets "Copy text": choose a picture, or share a screenshot to Beacon Remote, mark the part, read it, check
  the text, copy it. The viewer is a web page, where ML Kit does not run, so a screenshot of the remote screen is the way in.
- **Reading happens on the phone** with ML Kit's Latin model, which is part of the app. The picture is held in memory while
  the screen is open; it is not saved, sent or logged, and nothing is read or copied without a tap.
- The app sees only the chosen picture (Android's own picker) and refuses addresses that are not another app's content.
- Password fields show dots, so there is nothing to read; a password shown in clear is text like any other, and is read
  only if its owner marks it.

## What Google receives

Not the picture or the text. ML Kit does send technical figures: phone model, Android version, app version, a number for
this installation, speed, picture size, errors. Google documents no switch for it. The privacy page says so.

## Measured

Drawn text of known content, 12 to 40 px, dark, light and faint: 97.9 to 99.6 % of characters right. About 1.5 s a picture
on the emulator, which has no phone processor. Run it with `-PbeaconReadText=true` and `ReadTextBenchmark`.
Not measured: a real phone, other scripts than Latin, photos taken at an angle.
