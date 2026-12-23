character: engineer
---
**What you want to get done**

A colleague's model is in crabsim, called `two_parts`. A mill works on covers and on housings, one part at a time, and sends all of them straight to packing. Covers are always there, and a housing comes every 5 minutes. That isn't how the real cell works. Change the model so that it is:

- **The mill breaks down.** It is available 90% of the time, and a repair takes 10 minutes on average.
- **Housings are polished** after the mill, one at a time, 2 minutes each, and go to packing after that. The polisher isn't in the model yet, and it never breaks down.
- **Covers** still go straight from the mill to packing.

Then find out, for a long time such as 30 days:

1. **How many finished parts per hour** reach packing, covers and housings together?
2. **What share of the time is the polisher working?**
