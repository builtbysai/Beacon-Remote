# 0100: Google's Performance Monitoring is not used

Status: accepted December 28, 2026. The owner asked for it on Android, free, without Remote Config fetches, and asked to
stop any integration that might incur charges.

## Why not

Read from the library itself (`firebase-perf` 23.0.2) and Google's price page on December 28, 2026:

- **It can cost.** The library does not work without Remote Config and fetches from it by itself. Since September 1, 2026
  a project with billing pays for fetches above 100,000 a day. The project has billing for push (0091). Our use would be
  far below that, but there is no switch that rules it out.
- **It measures on its own.** Nothing we found switches off its own app-start and screen measurements separately on
  Android.

## Instead

The measurements exist already: first picture, round trip, input and decoding times are shown under Connection in each
session, and response time is measured as in [0071](0071-latency-budget-and-direct-video.md).

## Going back

Look again if Google frees these fetches of charge or offers a switch.
