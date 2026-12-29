# 0110: Less data on a limited line

Status: accepted December 29, 2026. Built for the owner's Windows computers; needs a real phone on mobile data.

## Problem

The picture gives way when a line is slow. On fast mobile data nothing is slow, and an hour of moving picture can use several gigabytes
of somebody's plan.

## Decision

- "Use less data" under More, This connection. It holds the picture to 1 Mbit/s, 7.5 MB a minute at the most. A still screen needs next to
  nothing either way.
- It is on by itself where the browser says the line is mobile or that it saves data. A choice made by hand counts for that kind of line
  and is kept in this browser. Moving between Wi-Fi and mobile data decides anew, during a connection too.
- The viewer asks the computer on the input channel, and the computer holds the rate, as it does for a full line or a relay. The lowest
  of the limits counts.
- Small frames are not sent twice then ([0071](0071-latency-budget-and-direct-video.md)): a lost one costs a moment more.

## What it does not mean

- Files, sound and a terminal are not limited. A person who sends a file on mobile data wants it sent.
- Safari and Firefox do not say what kind of line it is. There it is off until switched on.

## Measured on the virtual PC, December 29, 2026

| On screen                        | Without          | With             | After switching it off |
| -------------------------------- | ---------------- | ---------------- | ---------------------- |
| Scrolling text                   | 3.2 Mbit/s, 23/s | 0.5 Mbit/s, 23/s | 1.0 Mbit/s, 22/s       |
| Moving noise, the worst there is | 9.9 Mbit/s, 22/s | 1.0 Mbit/s, 1/s  | 11.2 Mbit/s, 23/s      |

Text that scrolls gets blurred and is sharp again when it stops.

## Not done

Phones as the computer being reached, and connections that ask first, which already start at a lower rate.
