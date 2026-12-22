shortest way: TODO

# 522 parts, and the second machine holds the line back

- **By hand:** the first part leaves after 50 + 55 = 105 s. The second machine never waits after that, so one part follows every 55 s: 1 + floor((28,800 − 105) / 55) = 522.
- **With the command line** (`crabsim --model … --length 8h`, 2026-12-22): 522 MUs out. The first machine works 94.4% of the time and is blocked 5.6%, once the buffer is full. The second works 99.8%.

## What counts as right

- **522.** 521 or 523 is right in substance if they rounded 65.2 an hour. Say so in the report.
- The second machine, for a reason that holds: it is the slower one, the buffer before it fills, the first gets blocked.

## Traps worth looking at

- The Results tab gives MUs an hour. The count stands in the Drain's own window.
- Without room for 20 set at the buffer, it has no limit. The count stays 522, but crabsim then names the first machine as the likely bottleneck.
- A run without an end at 8 hours shows another figure.
