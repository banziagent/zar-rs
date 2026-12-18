# zarlib fuzz campaign report

- **Run date (UTC):** 2026-12-18T21:33:52+00:00
- **Status:** PASS
- **Target:** `archive_and_frames`
- **Duration:** 61.53 seconds
- **Exit code:** 0
- **Fuzzer executions:** 1,917,502
- **Corpus inputs:** 242 before the run; 288 after the run
- **Corpus directory:** `/home/martin/Rust/zar-rs/fuzz/corpus/archive_and_frames`

## Tests and results

| Test | Result |
|---|---|
| Container header parsing (`ContainerHeader::read_from`) | PASS — campaign completed without a reported crash |
| Commit header parsing (`CommitHeader::read_fixed`) | PASS — campaign completed without a reported crash |
| Header frame parsing and decompression | PASS — campaign completed without a reported crash |
| Block frame parsing and decompression | PASS — campaign completed without a reported crash |
| Archive listing with resource limits | PASS — campaign completed without a reported crash |
| Archive extraction with resource limits | PASS — campaign completed without a reported crash |

## Command

```text
cargo +nightly fuzz run --sanitizer address archive_and_frames /home/martin/Rust/zar-rs/fuzz/corpus/archive_and_frames -- -max_total_time=60 -timeout=10 -max_len=4194304
```

## Final fuzzer output

The excerpt below contains the final 30 lines of captured output.

```text
#778139	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 8195 exec/s: 32422 rss: 240Mb L: 322/748 MS: 3 EraseBytes-ChangeBit-CrossOver-
#878745	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 9196 exec/s: 32546 rss: 240Mb L: 96/748 MS: 1 EraseBytes-
#880351	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 9209 exec/s: 32605 rss: 240Mb L: 191/748 MS: 1 EraseBytes-
#935893	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 9755 exec/s: 33424 rss: 240Mb L: 77/748 MS: 2 InsertByte-EraseBytes-
#991879	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 10301 exec/s: 33062 rss: 242Mb L: 240/748 MS: 1 EraseBytes-
#1028276	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 10652 exec/s: 33170 rss: 242Mb L: 664/748 MS: 2 InsertByte-EraseBytes-
#1048576	pulse  cov: 2194 ft: 2925 corp: 135/22Kb lim: 10847 exec/s: 32768 rss: 242Mb
#1053797	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 10899 exec/s: 32931 rss: 242Mb L: 91/748 MS: 1 EraseBytes-
#1136756	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 11718 exec/s: 32478 rss: 242Mb L: 68/748 MS: 4 ChangeByte-ChangeByte-ChangeBinInt-EraseBytes-
#1171542	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 12056 exec/s: 32542 rss: 243Mb L: 243/748 MS: 1 EraseBytes-
#1205114	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 12381 exec/s: 32570 rss: 243Mb L: 188/748 MS: 2 ChangeASCIIInt-EraseBytes-
#1243804	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 12758 exec/s: 32731 rss: 243Mb L: 171/748 MS: 5 CopyPart-ChangeBinInt-ChangeBit-ChangeByte-EraseBytes-
#1246958	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 12784 exec/s: 32814 rss: 243Mb L: 165/748 MS: 4 ChangeBit-CrossOver-CopyPart-EraseBytes-
#1348270	REDUCE cov: 2194 ft: 2925 corp: 135/22Kb lim: 13785 exec/s: 32884 rss: 243Mb L: 123/748 MS: 1 EraseBytes-
#1506277	NEW    cov: 2195 ft: 2926 corp: 136/22Kb lim: 15358 exec/s: 32745 rss: 243Mb L: 244/748 MS: 1 ShuffleBytes-
#1536123	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 15644 exec/s: 32683 rss: 243Mb L: 122/748 MS: 1 EraseBytes-
#1633895	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 16609 exec/s: 32037 rss: 246Mb L: 121/748 MS: 1 EraseBytes-
#1675832	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 17015 exec/s: 32227 rss: 246Mb L: 237/748 MS: 1 EraseBytes-
#1809224	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 18331 exec/s: 32307 rss: 246Mb L: 120/748 MS: 2 EraseBytes-InsertByte-
#1840800	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 18639 exec/s: 32294 rss: 246Mb L: 242/748 MS: 1 EraseBytes-
#1877056	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 18989 exec/s: 31814 rss: 246Mb L: 191/748 MS: 1 EraseBytes-
#1903902	REDUCE cov: 2195 ft: 2926 corp: 136/22Kb lim: 19255 exec/s: 31731 rss: 246Mb L: 242/748 MS: 1 EraseBytes-
#1917502	DONE   cov: 2195 ft: 2926 corp: 136/22Kb lim: 19381 exec/s: 31434 rss: 246Mb
###### Recommended dictionary. ######
"\001\000\000\017\377\360N^" # Uses: 46897
"V\005\000\000" # Uses: 37013
"1RAZ" # Uses: 34653
"\326\327\327\327" # Uses: 25745
###### End of recommended dictionary. ######
Done 1917502 runs in 61 second(s)
```
