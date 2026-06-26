# Jotham's renpai

renpai is a userspace tool for determining the actual memory requirement of 
containerized applications.

Using Linux psi and cgroup2 memory limits, renpai applies memory pressure on a 
container to page out the cold and unused memory pages that aren't necessary for
nominal workload performance. It adapts to load peaks and troughs and so provides
a working set profile of an application over time.

## Motivation

An example kernel compile job has a peak memory consumption of 800M:

    $ time make -j4 -s
    real    3m58.050s
    user    13m33.735s
    sys     1m30.130s

    $ sort -n memory.current-nolimit.log | tail -n 1
    803934208

However, when a memory limit of 600M is applied, the job finishes in
the same amount of time - with 25% less available memory:

    # echo 600M > memory.high

    $ time make -j4 -s
    real    4m0.654s
    user    13m28.493s
    sys     1m31.509s

    $ sort -n memory.current-600M.log | tail -n 1
    629116928

Clearly, the full 800M aren't required. But 600M still has an unknown
amount of slack - even a 400M limit doesn't materially affect runtime:

    # echo 400M > memory.high

    $ time make -j4 -s
    real    4m3.186s
    user    13m20.452s
    sys     1m31.085s

    $ sort -n memory.current-400M.log | tail -n 1
    419368960

At 300M, on the other hand, the workload struggles to make forward
progress and finish within a reasonable amount of time:

    # echo 300M > memory.high

    $ time make -j4 -s
    ^C
    real    9m9.974s
    user    10m59.315s
    sys     1m16.576s


## Trying it

Assumes you have sudo rights to be able to write to cgroup files.

First, build renpai. In the project directory, run:

```bash
cargo build --release
```

Open up two terminal tabs.

In the first tab, run:

```bash
git clone --depth 1 https://github.com/torvalds/linux.git
cd linux
make defconfig
sudo mkdir -p /sys/fs/cgroup/kernelbuild
echo "+memory" | sudo tee /sys/fs/cgroup/cgroup.subtree_control
sudo bash -c '
    echo $$ > /sys/fs/cgroup/kernelbuild/cgroup.procs
    exec sudo -u '"$(whoami)"' make -j'"$(nproc)"' -s
'
```

In the second tab, run:

```bash
sudo ./target/release/renpai /sys/fs/cgroup/kernelbuild
```

We might observe the following output:

```shell
Configuration: Conf {
    cgroup: "/sys/fs/cgroup/kernelbuild",
    min_size: Bytes(
        104857600,
    ),
    max_size: Bytes(
        107374182400,
    ),
    interval: 6,
    pressure: 10000.0,
    max_probe: 0.01,
    max_backoff: 1.0,
    coeff_probe: 10.0,
    coeff_backoff: 20.0,
}
2026-06-26 21:13:11: limit=296.53M pressure=0.000000 time_to_probe= 6 total=556315 delta=109572 integral=109572
2026-06-26 21:13:11:   adjust: 0.30
2026-06-26 21:13:12: limit=385.53M pressure=2.350000 time_to_probe= 5 total=723471 delta=167156 integral=167156
2026-06-26 21:13:12:   adjust: 0.70
2026-06-26 21:13:13: limit=654.83M pressure=2.350000 time_to_probe= 5 total=860319 delta=136848 integral=136848
2026-06-26 21:13:13:   adjust: 0.47
2026-06-26 21:13:14: limit=961.41M pressure=3.740000 time_to_probe= 5 total=917697 delta=57378 integral=57378
2026-06-26 21:13:14:   adjust: 0.08
2026-06-26 21:13:15: limit=1.02G pressure=3.740000 time_to_probe= 5 total=917829 delta=132 integral=132
2026-06-26 21:13:16: limit=1.02G pressure=3.420000 time_to_probe= 4 total=917870 delta=41 integral=173
2026-06-26 21:13:17: limit=1.02G pressure=3.420000 time_to_probe= 3 total=917870 delta=0 integral=173
2026-06-26 21:13:18: limit=1.02G pressure=2.800000 time_to_probe= 2 total=918143 delta=273 integral=446
2026-06-26 21:13:19: limit=1.02G pressure=2.800000 time_to_probe= 1 total=918143 delta=0 integral=446
2026-06-26 21:13:20: limit=1.02G pressure=2.290000 time_to_probe= 0 total=918143 delta=0 integral=446
2026-06-26 21:13:20:   adjust: -0.01
2026-06-26 21:13:21: limit=1.01G pressure=2.290000 time_to_probe= 5 total=918144 delta=1 integral=1
2026-06-26 21:13:22: limit=1.01G pressure=1.870000 time_to_probe= 4 total=918144 delta=0 integral=1
2026-06-26 21:13:23: limit=1.01G pressure=1.870000 time_to_probe= 3 total=918144 delta=0 integral=1
2026-06-26 21:13:24: limit=1.01G pressure=1.530000 time_to_probe= 2 total=918144 delta=0 integral=1
2026-06-26 21:13:25: limit=1.01G pressure=1.530000 time_to_probe= 1 total=919725 delta=1581 integral=1582
```


## Acknowledgements and Credits

This project is a Rust rewrite/port in Rust of the original **[Senpai](https://
github.com/facebookresearch/senpai)** program developed by **Facebook / Meta**.
Hence the name renpai.

It is written by hand for fun and educational purposes. As a result, it does some 
nonsensical pointless stuff.

The core logic, algorithms, and architecture are based on the original work by Facebook. 
All credit for the original design goes to the Facebook team and the respective contributors.

The README is also adapted from the original program.