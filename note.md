A daemon test that failed on `main` at 8ee6e8b3a no longer depends on which of two readings comes first.

The daemon reads the machine's load every ten seconds, for the graph of the last hour. That reading shows processors and memory, never disks. It still went through the step that reads the disks, with an empty list and a thread of its own.

The test `TestMachineReadingsFinishAndRecoverWhenTheHomeDiskProbeStalls` stops the first reading of the disks and expects the answer to name a timeout. On a busy machine the load loop started late and was the first one there. The test then held the wrong reading, and the right one answered at once. Twelve test shards instead of four make a CI machine busier, so this could show more often from now on.

The load reading now skips the disk step. The test lets the loop record a load before it asks for its own reading. Against a daemon without the change it fails each time, because the loop hangs in the disk step. With the change it passed ten of ten.

Users see no difference. The daemon starts one thread less every ten seconds while the machines view is on.
