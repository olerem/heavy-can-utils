// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use libc::{
    BPF_ABS, BPF_ALU, BPF_AND, BPF_JEQ, BPF_JMP, BPF_JSET, BPF_K, BPF_LD, BPF_RET, BPF_RSH, BPF_W,
    sock_filter,
};

pub fn generate_bpf_filter(pass_pgns: &[u32]) -> Vec<sock_filter> {
    if pass_pgns.is_empty() {
        return vec![sock_filter {
            code: (BPF_RET | BPF_K) as u16,
            jt: 0,
            jf: 0,
            k: 0,
        }];
    }

    let mut filter = Vec::new();
    let m = pass_pgns.len();

    // 0: LD W ABS 0 (load can_id)
    filter.push(sock_filter {
        code: (BPF_LD | BPF_W | BPF_ABS) as u16,
        jt: 0,
        jf: 0,
        k: 0,
    });

    // 1: JSET K 0x80000000, jt=0, jf=m+3 (drop if not EFF). Offsets are relative
    // to the next instruction, so jf must reach the final DROP at index m+5:
    // (1 + 1) + (m + 3) = m + 5. m+2 would land on ACCEPT instead, letting
    // non-EFF frames bypass the PGN filter.
    filter.push(sock_filter {
        code: (BPF_JMP | BPF_JSET | BPF_K) as u16,
        jt: 0,
        jf: (m + 3) as u8,
        k: 0x80000000,
    });

    // 2: AND K 0x03FFFF00
    filter.push(sock_filter {
        code: (BPF_ALU | BPF_AND | BPF_K) as u16,
        jt: 0,
        jf: 0,
        k: 0x03FFFF00,
    });

    // 3: RSH K 8
    filter.push(sock_filter {
        code: (BPF_ALU | BPF_RSH | BPF_K) as u16,
        jt: 0,
        jf: 0,
        k: 8,
    });

    // 4 to 4 + m - 1: JEQ K PGN
    for (i, pgn) in pass_pgns.iter().enumerate() {
        if i < m - 1 {
            filter.push(sock_filter {
                code: (BPF_JMP | BPF_JEQ | BPF_K) as u16,
                jt: (m - 1 - i) as u8,
                jf: 0,
                k: *pgn,
            });
        } else {
            // Last PGN check
            filter.push(sock_filter {
                code: (BPF_JMP | BPF_JEQ | BPF_K) as u16,
                jt: 0,
                jf: 1,
                k: *pgn,
            });
        }
    }

    // Accept: RET K 0xFFFFFFFF
    filter.push(sock_filter {
        code: (BPF_RET | BPF_K) as u16,
        jt: 0,
        jf: 0,
        k: 0xFFFFFFFF,
    });

    // Drop: RET K 0
    filter.push(sock_filter {
        code: (BPF_RET | BPF_K) as u16,
        jt: 0,
        jf: 0,
        k: 0,
    });

    filter
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CAN_EFF_FLAG: top bit of the can_id word the filter loads.
    const EFF: u32 = 0x8000_0000;
    const ACCEPT: u32 = 0xFFFF_FFFF;
    const DROP: u32 = 0;
    /// Sentinel returned by the interpreter on an opcode the generator never emits.
    const UNHANDLED: u32 = 0xDEAD_BEEF;

    /// An extended can_id carrying `pgn` where the filter extracts it
    /// (`AND 0x03FFFF00` then `RSH 8`).
    fn eff_id(pgn: u32) -> u32 {
        EFF | (pgn << 8)
    }

    /// Minimal classic-BPF interpreter for the opcodes `generate_bpf_filter`
    /// emits. Every load is `ABS 0`, so the "packet" is just the can_id word.
    /// Returns the `RET` value (ACCEPT or DROP), or `UNHANDLED` on an unexpected
    /// opcode.
    fn run(filter: &[sock_filter], can_id: u32) -> u32 {
        let mut a: u32 = 0;
        let mut pc: usize = 0;
        loop {
            let insn = &filter[pc];
            let code = insn.code;
            if code == (BPF_LD | BPF_W | BPF_ABS) as u16 {
                a = can_id;
                pc += 1;
            } else if code == (BPF_ALU | BPF_AND | BPF_K) as u16 {
                a &= insn.k;
                pc += 1;
            } else if code == (BPF_ALU | BPF_RSH | BPF_K) as u16 {
                a >>= insn.k;
                pc += 1;
            } else if code == (BPF_JMP | BPF_JSET | BPF_K) as u16 {
                let taken = if a & insn.k != 0 { insn.jt } else { insn.jf };
                pc += 1 + taken as usize;
            } else if code == (BPF_JMP | BPF_JEQ | BPF_K) as u16 {
                let taken = if a == insn.k { insn.jt } else { insn.jf };
                pc += 1 + taken as usize;
            } else if code == (BPF_RET | BPF_K) as u16 {
                return insn.k;
            } else {
                return UNHANDLED;
            }
        }
    }

    #[test]
    fn empty_pass_list_drops_all() {
        let f = generate_bpf_filter(&[]);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].code, (BPF_RET | BPF_K) as u16);
        assert_eq!(f[0].k, DROP);
        assert_eq!(run(&f, eff_id(0xF004)), DROP);
    }

    /// Regression guard for the EFF-check jump offset: a non-EFF frame must
    /// reach the final DROP, never ACCEPT. With the old `jf = m + 2` it landed
    /// on ACCEPT, letting standard-id frames bypass the PGN allowlist.
    #[test]
    fn non_eff_frames_are_dropped() {
        for m in 1..=6u32 {
            let pgns: Vec<u32> = (0..m).map(|i| 0xFE00 + i).collect();
            let f = generate_bpf_filter(&pgns);
            assert_eq!(
                run(&f, 0x0000_0123),
                DROP,
                "m={m}: standard-id frame must drop"
            );
        }
    }

    #[test]
    fn eff_frames_filter_by_pgn() {
        let pgns = [0xFE00u32, 0xF004, 0xFEF1];
        let f = generate_bpf_filter(&pgns);
        // Every allowed PGN is accepted.
        for &p in &pgns {
            assert_eq!(run(&f, eff_id(p)), ACCEPT, "pgn {p:#06X} should pass");
        }
        // An EFF frame with an unlisted PGN is dropped.
        assert_eq!(run(&f, eff_id(0xFEE5)), DROP, "unlisted pgn should drop");
    }
}
