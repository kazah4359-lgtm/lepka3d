//! From the field to triangles.
//!
//! Dual contouring: every small cube the surface passes through gets a point
//! placed where the planes of the surface nearby meet, so flat sides stay flat
//! and edges stay sharp. A cube the surface crosses in several separate sheets
//! gets a point for each sheet, which keeps thin walls from sticking together.

use crate::field::Body;
use glam::{Mat3, Vec3};
use rayon::prelude::*;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Linear light.
    pub colors: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
}

/// Cube corners: bit 0 is x, bit 1 is y, bit 2 is z. Edges as pairs of corners,
/// four along each axis.
const EDGES: [[u8; 2]; 12] = [
    [0, 1], [2, 3], [4, 5], [6, 7],
    [0, 2], [1, 3], [4, 6], [5, 7],
    [0, 4], [1, 5], [2, 6], [3, 7],
];

/// For each of the 256 ways a cube can be split: which sheet each edge belongs
/// to (255: the surface does not cross it), and the number of sheets.
struct Sheets {
    of: Vec<[u8; 12]>,
    count: Vec<u8>,
}

fn sheets() -> Sheets {
    let edge = |a: u8, b: u8| EDGES.iter().position(|e| *e == [a.min(b), a.max(b)]).unwrap();
    let mut s = Sheets { of: vec![[255; 12]; 256], count: vec![0; 256] };
    for case in 0..256usize {
        let inside = |c: u8| case >> c & 1 == 1;
        let mut next: [Vec<usize>; 12] = Default::default();
        for axis in 0..3u8 {
            let (u, v) = (1 << ((axis + 1) % 3), 1 << ((axis + 2) % 3));
            for side in [0u8, 1 << axis] {
                // corners around the face, in a circle
                let ring = [side, side | u, side | u | v, side | v];
                let crossed: Vec<usize> = (0..4).filter(|&i| inside(ring[i]) != inside(ring[(i + 1) % 4])).collect();
                let e = |i: usize| edge(ring[i % 4], ring[(i + 1) % 4]);
                match crossed.len() {
                    2 => {
                        next[e(crossed[0])].push(e(crossed[1]));
                        next[e(crossed[1])].push(e(crossed[0]));
                    }
                    4 => {
                        // inside corners stand diagonally: keep them apart. Both cubes
                        // that share this face decide the same way.
                        for i in (0..4).filter(|&i| inside(ring[i])) {
                            let (a, b) = (e(i + 3), e(i));
                            next[a].push(b);
                            next[b].push(a);
                        }
                    }
                    _ => {}
                }
            }
        }
        for start in 0..12 {
            if next[start].is_empty() || s.of[case][start] != 255 {
                continue;
            }
            let id = s.count[case];
            s.count[case] += 1;
            let mut todo = vec![start];
            while let Some(e) = todo.pop() {
                if s.of[case][e] == 255 {
                    s.of[case][e] = id;
                    todo.extend(&next[e]);
                }
            }
        }
    }
    s
}

/// One grid cell cut into `M`³ cubes.
struct Block {
    at: [u32; 3],
    case: Vec<u8>,
    first: Vec<u32>,
    points: Vec<(Vec3, Vec3, Vec3)>,
}

/// Triangles of the surface. Each grid cell is cut into `fine`³ cubes, so the
/// smallest detail is `grid.cell / fine`.
pub fn mesh(body: &Body, fine: u32) -> Mesh {
    let table = sheets();
    let g = &body.grid;
    let m = fine.max(1);
    let step = g.cell / m as f32;
    let place = |c: [u32; 3]| g.min + Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * step;
    let cells: Vec<[u32; 3]> = (0..g.n * g.n * g.n)
        .filter(|&i| g.cells[i as usize].empty == 0)
        .map(|i| [i % g.n, i / g.n % g.n, i / g.n / g.n])
        .collect();

    let mut blocks: Vec<Block> = cells
        .par_iter()
        .map(|&at| {
            let k = m + 1;
            let mut d = vec![0.0f32; (k * k * k) as usize];
            for z in 0..k {
                for y in 0..k {
                    for x in 0..k {
                        // the program is picked by the point, not by the block, so
                        // that neighbours get the same number to the last bit
                        let p = place([at[0] * m + x, at[1] * m + y, at[2] * m + z]);
                        d[(x + k * (y + k * z)) as usize] = body.dist(p);
                    }
                }
            }
            let mut b = Block { at, case: vec![0; (m * m * m) as usize], first: vec![0; (m * m * m) as usize], points: Vec::new() };
            for z in 0..m {
                for y in 0..m {
                    for x in 0..m {
                        let v: [f32; 8] = std::array::from_fn(|c| {
                            let c = c as u32;
                            d[(x + (c & 1) + k * (y + (c >> 1 & 1) + k * (z + (c >> 2)))) as usize]
                        });
                        let case = (0..8).fold(0usize, |a, c| a | usize::from(v[c] < 0.0) << c);
                        if case == 0 || case == 255 {
                            continue;
                        }
                        let i = (x + m * (y + m * z)) as usize;
                        b.case[i] = case as u8;
                        b.first[i] = b.points.len() as u32;
                        let lo = place([at[0] * m + x, at[1] * m + y, at[2] * m + z]);
                        let corner = |c: u8| lo + Vec3::new((c & 1) as f32, (c >> 1 & 1) as f32, (c >> 2) as f32) * step;
                        for sheet in 0..table.count[case] {
                            let mut planes = Vec::with_capacity(6);
                            for (e, ends) in EDGES.iter().enumerate() {
                                if table.of[case][e] == sheet {
                                    let (a, z) = (corner(ends[0]), corner(ends[1]));
                                    let p = cross(body, a, z, v[ends[0] as usize], v[ends[1] as usize]);
                                    planes.push((p, body.normal(p, step * 0.05)));
                                }
                            }
                            let p = meet(&planes, lo, step);
                            let n = body.normal(p, step * 0.05);
                            b.points.push((p, n, body.surf(p).mat.color));
                        }
                    }
                }
            }
            b
        })
        .collect();
    blocks.retain(|b| !b.points.is_empty());

    let mut out = Mesh::default();
    let mut index = HashMap::with_capacity(blocks.len());
    let mut base = Vec::with_capacity(blocks.len());
    for (i, b) in blocks.iter().enumerate() {
        index.insert(b.at, i);
        base.push(out.points.len() as u32);
        for (p, n, c) in &b.points {
            out.points.push(*p);
            out.normals.push(*n);
            out.colors.push(*c);
        }
    }
    // the point of the sheet that crosses edge `e` of the cube at `c`
    let point = |c: [u32; 3], e: usize| -> Option<u32> {
        let b = *index.get(&[c[0] / m, c[1] / m, c[2] / m])?;
        let i = (c[0] % m + m * (c[1] % m + m * (c[2] % m))) as usize;
        let sheet = table.of[blocks[b].case[i] as usize][e];
        (sheet != 255).then(|| base[b] + blocks[b].first[i] + sheet as u32)
    };
    let tris: Vec<Vec<[u32; 3]>> = blocks
        .par_iter()
        .map(|b| {
            let mut tris = Vec::new();
            for i in 0..m * m * m {
                let case = b.case[i as usize];
                if case == 0 {
                    continue;
                }
                let c = [b.at[0] * m + i % m, b.at[1] * m + i / m % m, b.at[2] * m + i / m / m];
                // each crossed lattice edge gives one four-sided piece; it is built by
                // the cube that has the edge at its low corner
                for axis in 0..3usize {
                    let inside = case & 1 == 1;
                    if inside == (case >> (1 << axis) & 1 == 1) {
                        continue;
                    }
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    if c[u] == 0 || c[v] == 0 {
                        continue;
                    }
                    let mut quad = [0u32; 4];
                    let mut whole = true;
                    for (k, (du, dv)) in [(0u32, 0u32), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
                        let mut q = c;
                        q[u] -= du;
                        q[v] -= dv;
                        let a = (du << u | dv << v) as u8;
                        let e = EDGES.iter().position(|x| *x == [a, a | 1 << axis]).unwrap();
                        match point(q, e) {
                            Some(p) => quad[k] = p,
                            None => whole = false,
                        }
                    }
                    if !whole {
                        continue;
                    }
                    let [p, q, r, s] = quad;
                    let at = |i: u32| out.points[i as usize];
                    // split along the diagonal that folds less
                    let fold = |a: u32, b: u32, c: u32, d: u32| {
                        let n1 = (at(b) - at(a)).cross(at(c) - at(a)).normalize_or_zero();
                        let n2 = (at(c) - at(a)).cross(at(d) - at(a)).normalize_or_zero();
                        n1.dot(n2)
                    };
                    let mut two = if fold(p, q, r, s) >= fold(q, r, s, p) { [[p, q, r], [p, r, s]] } else { [[q, r, s], [q, s, p]] };
                    if !inside {
                        two.iter_mut().for_each(|t| t.swap(1, 2));
                    }
                    tris.extend(two);
                }
            }
            tris
        })
        .collect();
    out.tris = tris.concat();
    out
}

/// Where the surface crosses the edge from `a` to `b`.
fn cross(body: &Body, a: Vec3, b: Vec3, mut da: f32, mut db: f32) -> Vec3 {
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    let mut t = 0.5;
    for _ in 0..4 {
        t = (lo + (hi - lo) * da / (da - db)).clamp(lo + (hi - lo) * 0.02, hi - (hi - lo) * 0.02);
        let d = body.dist(a.lerp(b, t));
        if (d < 0.0) == (da < 0.0) {
            (lo, da) = (t, d);
        } else {
            (hi, db) = (t, d);
        }
        if d.abs() < 1e-7 {
            break;
        }
    }
    a.lerp(b, t)
}

/// The point closest to all the planes, pulled a little towards their middle.
fn meet(planes: &[(Vec3, Vec3)], lo: Vec3, step: f32) -> Vec3 {
    let mid = planes.iter().map(|p| p.0).sum::<Vec3>() / planes.len() as f32;
    let mut a = Mat3::from_diagonal(Vec3::splat(0.02 * planes.len() as f32));
    let mut b = Vec3::ZERO;
    for (p, n) in planes {
        a += Mat3::from_cols(*n * n.x, *n * n.y, *n * n.z);
        b += *n * n.dot(*p - mid);
    }
    let p = mid + a.inverse() * b;
    // never leave the cube: that is what makes faces overlap
    if p.is_finite() { p.clamp(lo, lo + step) } else { mid }
}

pub struct Health {
    /// Edges that do not have exactly two sides: 0 means the mesh is closed.
    pub open: usize,
    /// Edges shared by four or more sides: two sheets touch along a line.
    pub shared: usize,
    pub volume: f64,
    pub area: f64,
    /// Separate pieces.
    pub pieces: usize,
}

impl Mesh {
    pub fn health(&self) -> Health {
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        let mut counts: HashMap<(u32, u32), u32> = HashMap::new();
        let mut up: Vec<u32> = (0..self.points.len() as u32).collect();
        fn root(up: &mut [u32], mut i: u32) -> u32 {
            while up[i as usize] != i {
                up[i as usize] = up[up[i as usize] as usize];
                i = up[i as usize];
            }
            i
        }
        let (mut volume, mut area) = (0.0, 0.0);
        for t in &self.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
                *counts.entry((a.min(b), a.max(b))).or_default() += 1;
                let (x, y) = (root(&mut up, a), root(&mut up, b));
                up[x as usize] = y;
            }
            let [a, b, c] = t.map(|i| self.points[i as usize].as_dvec3());
            volume += a.dot(b.cross(c)) / 6.0;
            area += (b - a).cross(c - a).length() * 0.5;
        }
        let mut used: Vec<u32> = self.tris.iter().map(|t| root(&mut up, t[0])).collect();
        used.sort_unstable();
        used.dedup();
        Health {
            open: edges.values().filter(|v| **v != 0).count(),
            shared: counts.values().filter(|v| **v > 2).count(),
            volume,
            area,
            pieces: used.len(),
        }
    }

    /// Corners of each triangle with their own normals where the surface has a sharp edge.
    fn corners(&self) -> (Vec<u32>, Vec<(u32, Vec3)>) {
        let mut out: Vec<(u32, Vec3)> = Vec::with_capacity(self.points.len());
        let mut seen: HashMap<(u32, [i8; 3]), u32> = HashMap::new();
        let mut index = Vec::with_capacity(self.tris.len() * 3);
        for t in &self.tris {
            let [a, b, c] = t.map(|i| self.points[i as usize]);
            let flat = (b - a).cross(c - a).normalize_or_zero();
            for &i in t {
                let n = self.normals[i as usize];
                let sharp = flat != Vec3::ZERO && n.dot(flat) < 0.85;
                let n = if sharp { flat } else { n };
                let key = if sharp { (n * 24.0).round().to_array().map(|v| v as i8) } else { [127; 3] };
                let k = *seen.entry((i, key)).or_insert_with(|| {
                    out.push((i, n));
                    out.len() as u32 - 1
                });
                index.push(k);
            }
        }
        (index, out)
    }

    /// Binary STL, Z up as slicers expect. `mm` is how many millimetres one unit is.
    pub fn stl(&self, mm: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(84 + self.tris.len() * 50);
        let mut head = [0u8; 80];
        head[..7].copy_from_slice(b"lepka3d");
        out.extend(head);
        out.extend((self.tris.len() as u32).to_le_bytes());
        for t in &self.tris {
            let p = t.map(|i| {
                let p = self.points[i as usize] * mm;
                Vec3::new(p.x, -p.z, p.y)
            });
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            for v in [n, p[0], p[1], p[2]] {
                for x in v.to_array() {
                    out.extend(x.to_le_bytes());
                }
            }
            out.extend([0u8; 2]);
        }
        out
    }

    /// OBJ with colours after the coordinates, which most programs understand.
    pub fn obj(&self) -> String {
        use std::fmt::Write;
        let mut s = String::from("# lepka3d\n");
        let c = |v: f32| crate::world::linear_to_srgb(v);
        for (p, k) in self.points.iter().zip(&self.colors) {
            let _ = writeln!(s, "v {} {} {} {:.4} {:.4} {:.4}", p.x, p.y, p.z, c(k.x), c(k.y), c(k.z));
        }
        for n in &self.normals {
            let _ = writeln!(s, "vn {:.4} {:.4} {:.4}", n.x, n.y, n.z);
        }
        for t in &self.tris {
            let [a, b, c] = t.map(|i| i + 1);
            let _ = writeln!(s, "f {a}//{a} {b}//{b} {c}//{c}");
        }
        s
    }

    /// Binary glTF with colours at the points: opens in game engines and in Blender.
    pub fn glb(&self) -> Vec<u8> {
        let (index, corners) = self.corners();
        let mut bin: Vec<u8> = Vec::new();
        let put = |bin: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|x| bin.extend(x.to_le_bytes()));
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for (i, _) in &corners {
            let p = self.points[*i as usize];
            (lo, hi) = (lo.min(p), hi.max(p));
            put(&mut bin, &p.to_array());
        }
        for (_, n) in &corners {
            put(&mut bin, &n.to_array());
        }
        for (i, _) in &corners {
            put(&mut bin, &self.colors[*i as usize].to_array());
        }
        for i in &index {
            bin.extend(i.to_le_bytes());
        }
        let (n, k) = (corners.len(), index.len());
        let json = format!(
            concat!(
                r#"{{"asset":{{"version":"2.0","generator":"lepka3d"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"#,
                r#""materials":[{{"pbrMetallicRoughness":{{"metallicFactor":0,"roughnessFactor":0.65}}}}],"#,
                r#""meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"COLOR_0":2}},"indices":3,"material":0}}]}}],"#,
                r#""buffers":[{{"byteLength":{total}}}],"bufferViews":["#,
                r#"{{"buffer":0,"byteOffset":0,"byteLength":{v},"target":34962}},{{"buffer":0,"byteOffset":{v},"byteLength":{v},"target":34962}},"#,
                r#"{{"buffer":0,"byteOffset":{v2},"byteLength":{v},"target":34962}},{{"buffer":0,"byteOffset":{v3},"byteLength":{i},"target":34963}}],"#,
                r#""accessors":[{{"bufferView":0,"componentType":5126,"count":{n},"type":"VEC3","min":[{lx},{ly},{lz}],"max":[{hx},{hy},{hz}]}},"#,
                r#"{{"bufferView":1,"componentType":5126,"count":{n},"type":"VEC3"}},{{"bufferView":2,"componentType":5126,"count":{n},"type":"VEC3"}},"#,
                r#"{{"bufferView":3,"componentType":5125,"count":{k},"type":"SCALAR"}}]}}"#
            ),
            total = bin.len(),
            v = n * 12,
            v2 = n * 24,
            v3 = n * 36,
            i = k * 4,
            n = n,
            k = k,
            lx = lo.x, ly = lo.y, lz = lo.z, hx = hi.x, hy = hi.y, hz = hi.z,
        );
        let mut json = json.into_bytes();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let mut out = Vec::with_capacity(28 + json.len() + bin.len());
        out.extend(b"glTF");
        out.extend(2u32.to_le_bytes());
        out.extend((28 + json.len() as u32 + bin.len() as u32).to_le_bytes());
        out.extend((json.len() as u32).to_le_bytes());
        out.extend(b"JSON");
        out.extend(json);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }
}
