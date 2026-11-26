use super::*;
use crate::emit::shader::{
    MESH_CTRL_ARGS_OFFSET, MESH_IDX_CAP, MESH_VTX_CAP_DWORDS, Mesh, SLOT_MESH_CTRL, SLOT_MESH_IDX,
    SLOT_MESH_VTX,
};

impl Lower<'_> {
    fn mesh_scale(&mut self, value: V, scale: u32) -> V {
        let scale = self.s.m.i32(scale);
        self.s.m.bin(self.cur, Bin::Mul, value, scale)
    }

    fn mesh_add(&mut self, value: V, offset: u32) -> V {
        let offset = self.s.m.i32(offset);
        self.s.m.bin(self.cur, Bin::Add, value, offset)
    }

    fn mesh_store(&mut self, handle: V, index: V, value: V) {
        let addr = self.mesh_scale(index, 4);
        let undef = self.s.m.undef(self.s.t.i32);
        let mask = self.s.m.i8(1);
        let align = self.s.m.i32(4);
        self.s.op(
            self.cur,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            self.s.t.void,
            140,
            &[handle, addr, undef, value, undef, undef, undef, mask, align],
        );
    }

    fn mesh_atomic(&mut self, h: V, offset: u32, kind: u32, value: V) -> V {
        let at = self.s.m.i32(offset);
        let op = self.s.m.i32(kind);
        let undef = self.s.m.undef(self.s.t.i32);
        self.s.op(
            self.cur,
            "atomicBinOp.i32",
            Attr::NoUnwind,
            self.s.t.i32,
            78,
            &[h, op, at, undef, undef, value],
        )
    }

    fn mesh_strides(&self) -> (u32, u32) {
        let stride = |sig: &[SigElement]| sig.iter().map(|e| u32::from(e.cols)).sum();
        (stride(&self.s.outputs), stride(&self.s.prims))
    }

    pub(super) fn emulated_prologue(&mut self, mesh: Mesh) -> Result<(), Why> {
        let lanes = self.s.threads.expect("mesh group")[0];
        if mesh.topology != 2 || !(1..=256).contains(&lanes) || self.s.lds_dwords > 8192 {
            return Err("mesh group outside the compute triangle path");
        }
        let vertices = lanes.min(mesh.max_vertices).min(256);
        let triangles = lanes.min(mesh.max_primitives).min(256);
        let (vstride, pstride) = self.mesh_strides();
        // Align each group's dword block to 128 dwords (`2^7`) so `base >> 7` fits in
        // 16 bits (`[16..31]`) up to `MESH_VTX_CAP_DWORDS = 2^23` (32 MiB), leaving a
        // full 8 bits (`0..255`) for `prim` (`[8..15]`) and 8 bits (`0..255`) for `v` (`[0..7]`).
        let block = (vertices * vstride + triangles * pstride).next_multiple_of(128);
        if block == 0 || triangles == 0 || vertices == 0 {
            return Err("mesh group without drawable triangle outputs");
        }
        let indices = triangles * 3;
        let capacity = (MESH_VTX_CAP_DWORDS / block).min(MESH_IDX_CAP / indices);
        let ctrl = self.s.root_uav_handle(SLOT_MESH_CTRL);
        let flat = self.mesh_thread();
        let zero = self.s.m.i32(0);
        let leader = self.s.m.cmp(self.cur, pred::EQ, flat, zero);
        let shared = self.s.lds();
        let alloc_idx = self.s.m.i32(self.s.lds_dwords - 2);
        let alloc_ptr = self.s.m.element(self.cur, shared, alloc_idx);
        let last = self.s.m.i32(self.s.lds_dwords - 1);
        let ptr = self.s.m.element(self.cur, shared, last);
        let taken = self.begin_guarded(Some(leader));
        let one = self.s.m.i32(1);
        let ticket = self.mesh_atomic(ctrl, 0, 0, one);
        self.s.m.store(self.cur, ptr, ticket);
        let default_counts = self.s.m.i32(vertices | (triangles << 16));
        self.s.m.store(self.cur, alloc_ptr, default_counts);
        self.end_guarded(taken, &[]);
        // Every lane receives the same ticket and default counts, including groups spanning waves.
        let sync = self.s.m.i32(9); // SyncThreadGroup | TGSMFence
        self.s.op(
            self.cur,
            "barrier",
            Attr::NoDuplicate,
            self.s.t.void,
            80,
            &[sync],
        );
        let group = self.s.m.load(self.cur, ptr);
        let cap = self.s.m.i32(capacity);
        let fits = self.s.m.cmp(self.cur, pred::IULT, group, cap);
        let valid = self.s.m.new_block();
        let exhausted = self.s.m.new_block();
        self.s
            .m
            .terminate(self.cur, Term::CondBr(fits, valid, exhausted));
        self.s.m.terminate(exhausted, Term::Ret);
        self.cur = valid;
        let vbase = self.mesh_scale(group, block);
        let ibase = self.mesh_scale(group, indices);
        self.emulated_bases = Some((vbase, ibase));
        // The valid slots form a prefix even if groups finish out of order.
        let taken = self.begin_guarded(Some(leader));
        let count = self.mesh_add(ibase, indices);
        self.mesh_atomic(ctrl, MESH_CTRL_ARGS_OFFSET, 7, count); // unsigned max
        self.end_guarded(taken, &[]);
        // Pre-poison this lane's `SV_Position.x` slot in `SLOT_MESH_VTX` with `NaN` so
        // unwritten vertex slots never inherit stale world positions from earlier draws.
        if let Some(pos_id) = self.s.outputs.iter().position(|e| e.kind == 3) {
            let pos_off: u32 = self.s.outputs[..pos_id].iter().map(|e| u32::from(e.cols)).sum();
            let vlimit = self.s.m.i32(vertices);
            let writes_vtx = self.s.m.cmp(self.cur, pred::IULT, flat, vlimit);
            let taken = self.begin_guarded(Some(writes_vtx));
            let vrel = self.mesh_scale(flat, vstride);
            let vstart = self.s.m.bin(self.cur, Bin::Add, vbase, vrel);
            let vaddr = self.mesh_add(vstart, pos_off);
            let vh = self.s.root_uav_handle(SLOT_MESH_VTX);
            let nan_bits = self.s.m.i32(0x7FC0_0000);
            self.mesh_store(vh, vaddr, nan_bits);
            self.end_guarded(taken, &[]);
        }
        let limit = self.s.m.i32(triangles);
        let emits = self.s.m.cmp(self.cur, pred::IULT, flat, limit);
        let taken = self.begin_guarded(Some(emits));
        let relative = self.mesh_scale(flat, 3);
        let first = self.s.m.bin(self.cur, Bin::Add, ibase, relative);
        let h = self.s.root_uav_handle(SLOT_MESH_IDX);
        // Lanes whose original program never exports a primitive stay degenerate.
        for k in 0..3 {
            let at = self.mesh_add(first, k);
            self.mesh_store(h, at, zero);
        }
        self.end_guarded(taken, &[]);
        Ok(())
    }

    /// Records dynamic vertex and primitive counts from `s_sendmsg(GS_ALLOC_REQ)` (`m0`).
    pub(super) fn emulated_alloc_req(&mut self, m0: V) {
        if self.emulated_bases.is_none() || self.s.lds_dwords < 2 {
            return;
        }
        let c = self.cur;
        let mask11 = self.s.m.i32(0x7FF);
        let k12 = self.s.m.i32(12);
        let k16 = self.s.m.i32(16);
        let v_cnt = self.s.m.bin(c, Bin::And, m0, mask11);
        let p_shr = self.s.m.bin(c, Bin::LShr, m0, k12);
        let p_cnt = self.s.m.bin(c, Bin::And, p_shr, mask11);
        let p_hi = self.s.m.bin(c, Bin::Shl, p_cnt, k16);
        let packed = self.s.m.bin(c, Bin::Or, v_cnt, p_hi);
        let shared = self.s.lds();
        let alloc_idx = self.s.m.i32(self.s.lds_dwords - 2);
        let alloc_ptr = self.s.m.element(c, shared, alloc_idx);
        self.s.m.store(c, alloc_ptr, packed);
    }

    pub(super) fn emulated_attribute(&mut self, id: usize, col: u8, primitive: bool, value: V) {
        let (base, _) = self.emulated_bases.expect("mesh group allocated");
        let (vs, ps) = self.mesh_strides();
        let flat = self.mesh_thread();
        let (sig, stride, prefix) = if primitive {
            let vertices = self
                .s
                .mesh
                .unwrap()
                .max_vertices
                .min(self.s.threads.unwrap()[0]);
            (&self.s.prims, ps, vertices * vs)
        } else {
            (&self.s.outputs, vs, 0)
        };
        let offset =
            prefix + sig[..id].iter().map(|e| u32::from(e.cols)).sum::<u32>() + u32::from(col);
        let rel = self.mesh_scale(flat, stride);
        let start = self.s.m.bin(self.cur, Bin::Add, base, rel);
        let address = self.mesh_add(start, offset);
        let h = self.s.root_uav_handle(SLOT_MESH_VTX);
        self.mesh_store(h, address, value);
    }

    pub(super) fn emulated_triangle(&mut self, flat: V, indices: [V; 3], mut culled: V) {
        let (base, ibase) = self.emulated_bases.expect("mesh group allocated");
        let (vs, ps) = self.mesh_strides();
        let c = self.cur;
        // Enforce dynamic `GS_ALLOC_REQ` `(vert_count, prim_count)` bounds from LDS.
        let shared = self.s.lds();
        let alloc_idx = self.s.m.i32(self.s.lds_dwords - 2);
        let alloc_ptr = self.s.m.element(c, shared, alloc_idx);
        let counts = self.s.m.load(c, alloc_ptr);
        let mask16 = self.s.m.i32(0xFFFF);
        let k16 = self.s.m.i32(16);
        let v_cnt = self.s.m.bin(c, Bin::And, counts, mask16);
        let p_cnt = self.s.m.bin(c, Bin::LShr, counts, k16);
        let prim_oob = self.s.m.cmp(c, pred::IUGE, flat, p_cnt);
        culled = self.s.m.bin(c, Bin::Or, culled, prim_oob);
        for &vi in &indices {
            let v_oob = self.s.m.cmp(c, pred::IUGE, vi, v_cnt);
            culled = self.s.m.bin(c, Bin::Or, culled, v_oob);
        }

        let rel = self.mesh_scale(flat, 3);
        let first = self.s.m.bin(self.cur, Bin::Add, ibase, rel);
        let h = self.s.root_uav_handle(SLOT_MESH_IDX);
        let zero = self.s.m.i32(0);
        let mask8 = self.s.m.i32(0xFF);
        let primitive = if ps != 0 {
            // 32-bit packed `SV_VertexID`: `((base >> 7) << 16) | ((flat & 0xFF) << 8) | (v & 0xFF)`.
            let group = self.mesh_scale(base, 512); // (dword base / 128) << 16
            let prim_masked = self.s.m.bin(self.cur, Bin::And, flat, mask8);
            let prim = self.mesh_scale(prim_masked, 256);
            Some(self.s.m.bin(self.cur, Bin::Or, group, prim))
        } else {
            None
        };
        for (k, v) in indices.into_iter().enumerate() {
            let id = if let Some(p) = primitive {
                let v_masked = self.s.m.bin(self.cur, Bin::And, v, mask8);
                self.s.m.bin(self.cur, Bin::Or, p, v_masked)
            } else {
                let vertex = self.mesh_scale(v, vs);
                self.s.m.bin(self.cur, Bin::Add, base, vertex)
            };
            let index = self.s.m.select(self.cur, culled, zero, id);
            let address = self.mesh_add(first, k as u32);
            self.mesh_store(h, address, index);
        }
    }
}
