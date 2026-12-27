//! Models: decoding, and everything done to one before it is drawn.

use crate::tables::{Turn, div};
use lc_io::Reader;
use std::{collections::HashMap, sync::Arc};

/// Bits of a face's type.
pub(crate) const FLAT: i16 = 1;
pub(crate) const TEXTURED: i16 = 2;
/// A face that is never drawn.
pub(crate) const HIDDEN: i16 = -1;

/// The sum of the normals of the faces around a vertex, and how many there are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Normal {
    pub sum: [i32; 3],
    pub count: i32,
}

/// The upright cylinder around a model, and for shared lighting also its box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bounds {
    /// Extent above the origin; positive.
    pub above: i32,
    pub below: i32,
    pub radius: i32,
    /// Distance from the origin to the furthest corner of the cylinder above it.
    pub(crate) min_depth: i32,
    /// `min_depth` plus the same distance below.
    pub(crate) max_depth: i32,
    pub(crate) x: (i32, i32),
    pub(crate) z: (i32, i32),
}

/// Vertices or faces listed by label.
#[derive(Debug, Default)]
pub(crate) struct Groups {
    starts: Vec<u32>,
    members: Vec<u16>,
}

impl Groups {
    fn new(labels: &[u8]) -> Self {
        let count = labels.iter().max().map_or(0, |&m| m as usize + 1);
        let mut starts = vec![0u32; count + 1];
        for &label in labels {
            starts[label as usize + 1] += 1;
        }
        for i in 0..count {
            starts[i + 1] += starts[i];
        }
        let mut next = starts.clone();
        let mut members = vec![0; labels.len()];
        for (i, &label) in labels.iter().enumerate() {
            members[next[label as usize] as usize] = i as u16;
            next[label as usize] += 1;
        }
        Groups { starts, members }
    }

    #[inline]
    pub fn get(&self, label: u8) -> &[u16] {
        match self.starts.get(label as usize..label as usize + 2) {
            Some(&[from, to]) => &self.members[from as usize..to as usize],
            _ => &[],
        }
    }
}

/// The direction light comes from, with its strength as length.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Light {
    pub ambient: i32,
    pub contrast: i32,
    pub from: [i32; 3],
}

impl Light {
    /// The divisor for lighting: contrast scaled by the length of the direction.
    pub fn scale(&self) -> i32 {
        let [x, y, z] = self.from.map(|v| v as f64);
        self.contrast.wrapping_mul((x * x + y * y + z * z).sqrt() as i32) >> 8
    }

    fn level(&self, normal: [i32; 3], divisor: i32) -> i32 {
        let dot = (0..3).fold(0i32, |sum, i| sum.wrapping_add(self.from[i].wrapping_mul(normal[i])));
        self.ambient.wrapping_add(div(dot, divisor))
    }
}

/// A triangle mesh. Its arrays are copied only when changed, so variants of one model share most.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub(crate) x: Arc<Vec<i32>>,
    pub(crate) y: Arc<Vec<i32>>,
    pub(crate) z: Arc<Vec<i32>>,
    /// Always valid vertex indices.
    pub(crate) faces: Arc<Vec<[u16; 3]>>,
    /// [`FLAT`] and [`TEXTURED`] bits, above them the index of the texture axes. Absent means 0.
    pub(crate) types: Option<Arc<Vec<i16>>>,
    /// Drawing order; when absent, all faces are drawn back to front.
    pub(crate) priorities: Option<Arc<Vec<u8>>>,
    pub(crate) priority: i32,
    /// Transparency. Absent means opaque.
    pub(crate) alpha: Option<Arc<Vec<u8>>>,
    /// Packed HSL or texture id. Dropped by lighting if no face is textured.
    pub(crate) colours: Option<Arc<Vec<u16>>>,
    /// Valid vertex indices of the origin and axis ends of each texture placement.
    pub(crate) axes: Arc<Vec<[u16; 3]>>,
    vertex_labels: Option<Arc<Vec<u8>>>,
    face_labels: Option<Arc<Vec<u8>>>,
    pub(crate) vertex_groups: Option<Arc<Groups>>,
    pub(crate) face_groups: Option<Arc<Groups>>,
    /// Lit colours per corner; flat faces use the first only.
    pub(crate) shade: Arc<Vec<[u16; 3]>>,
    /// Kept while lighting waits for the neighbours, whose normals are merged into these.
    pub(crate) normals: Vec<Normal>,
    /// The normals before merging.
    pub(crate) own_normals: Option<Arc<Vec<Normal>>>,
    pub(crate) bounds: Bounds,
    /// Height at which objects lie on top of this model.
    pub(crate) raise: i32,
}

fn get<T: Copy + Default>(list: &Option<Arc<Vec<T>>>, i: usize) -> T {
    list.as_ref().map_or(T::default(), |l| l[i])
}

fn edit<T: Copy>(list: &mut Arc<Vec<T>>, f: impl FnMut(&mut T)) {
    Arc::make_mut(list).iter_mut().for_each(f);
}

/// Lit colour of an HSL colour, or the darkness of a texture.
pub(crate) fn lit(colour: u16, level: i32, kind: i16) -> u16 {
    if kind & TEXTURED != 0 {
        (127 - level.clamp(0, 127)) as u16
    } else {
        (colour & 0xff80) + (level.wrapping_mul((colour & 0x7f) as i32) >> 7).clamp(2, 126) as u16
    }
}

impl Model {
    /// Decodes a model file. Returns `None` if it is damaged.
    pub fn decode(data: &[u8]) -> Option<Model> {
        let mut r = Reader::new(data);
        r.pos = data.len().checked_sub(18)?;
        let (points, faces, axes) = (r.g2() as usize, r.g2() as usize, r.g1() as usize);
        let [types, priority, alpha, face_labels, vertex_labels] = [0; 5].map(|_| r.g1());
        let [x_len, y_len, z_len, index_len] = [0; 4].map(|_| r.g2() as usize);

        let mut pos = 0;
        let mut section = |len: usize| {
            let mut r = Reader::new(data);
            r.pos = pos;
            pos += len;
            r
        };
        let mut present = section(points);
        let mut orders = section(faces);
        let mut bytes = |on: bool, len: usize| -> Option<Vec<u8>> { on.then(|| section(len).gdata(len).to_vec()) };
        let priorities = bytes(priority == 255, faces);
        let face_labels = bytes(face_labels == 1, faces);
        let types = bytes(types == 1, faces);
        let vertex_labels = bytes(vertex_labels == 1, points);
        let alpha = bytes(alpha == 1, faces);
        let mut indices = section(index_len);
        let mut colours = section(faces * 2);
        let mut axis = section(axes * 6);
        let mut deltas = [section(x_len), section(y_len), section(z_len)];
        if pos > data.len() {
            return None;
        }

        let mut coords = [0; 3].map(|_| Vec::with_capacity(points));
        let mut at = [0i32; 3];
        for _ in 0..points {
            let flags = present.g1();
            for i in 0..3 {
                if flags >> i & 1 != 0 {
                    at[i] += deltas[i].gsmart();
                }
                coords[i].push(at[i]);
            }
        }

        // Faces come as strips: most reuse two corners of the one before.
        let (mut a, mut b, mut c, mut last) = (0, 0, 0, 0);
        let mut index = |last: &mut i32| {
            *last += indices.gsmart();
            *last
        };
        let mut corners = Vec::with_capacity(faces);
        for _ in 0..faces {
            match orders.g1() {
                1 => {
                    a = index(&mut last);
                    b = index(&mut last);
                    c = index(&mut last);
                }
                2 => {
                    b = c;
                    c = index(&mut last);
                }
                3 => {
                    a = c;
                    c = index(&mut last);
                }
                4 => {
                    (a, b) = (b, a);
                    c = index(&mut last);
                }
                _ => {}
            }
            if [a, b, c].iter().any(|i| !(0..points as i32).contains(i)) {
                return None;
            }
            corners.push([a as u16, b as u16, c as u16]);
        }
        let axes: Vec<_> = (0..axes).map(|_| [0; 3].map(|_| axis.g2() as u16)).collect();
        if axes.iter().flatten().any(|&i| i as usize >= points) {
            return None;
        }
        let [x, y, z] = coords.map(Arc::new);
        Some(Model {
            x,
            y,
            z,
            faces: Arc::new(corners),
            types: types.map(|t| Arc::new(t.into_iter().map(i16::from).collect())),
            priority: if priorities.is_some() { 0 } else { priority },
            priorities: priorities.map(Arc::new),
            alpha: alpha.map(Arc::new),
            colours: Some(Arc::new((0..faces).map(|_| colours.g2() as u16).collect())),
            axes: Arc::new(axes),
            vertex_labels: vertex_labels.map(Arc::new),
            face_labels: face_labels.map(Arc::new),
            ..Default::default()
        })
    }

    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    pub fn vertex_count(&self) -> usize {
        self.x.len()
    }

    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// Joins models that are not lit yet, merging vertices at the same place.
    pub fn join(parts: &[&Model]) -> Model {
        let mut out = Model { vertex_labels: Some(Arc::default()), ..Default::default() };
        out.append_faces(parts, false);
        let mut seen = HashMap::new();
        let (mut coords, mut labels) = ([const { Vec::new() }; 3], Vec::new());
        let mut faces = Vec::with_capacity(parts.iter().map(|m| m.faces.len()).sum());
        let mut axes = Vec::new();
        for model in parts {
            let mut add = |corners: &[u16; 3]| {
                corners.map(|v| {
                    let v = v as usize;
                    let at = [model.x[v], model.y[v], model.z[v]];
                    *seen.entry(at).or_insert_with(|| {
                        coords.iter_mut().zip(at).for_each(|(c, v)| c.push(v));
                        labels.push(get(&model.vertex_labels, v));
                        (labels.len() - 1) as u16
                    })
                })
            };
            faces.extend(model.faces.iter().map(&mut add));
            axes.extend(model.axes.iter().map(&mut add));
        }
        if parts.iter().any(|m| m.face_labels.is_some()) {
            let labels = parts.iter().flat_map(|m| (0..m.faces.len()).map(|f| get(&m.face_labels, f)));
            out.face_labels = Some(Arc::new(labels.collect()));
        }
        [out.x, out.y, out.z] = coords.map(Arc::new);
        out.faces = Arc::new(faces);
        out.axes = Arc::new(axes);
        out.vertex_labels = Some(Arc::new(labels));
        out
    }

    /// Sets the types, priorities, transparencies and colours of the joined parts, reusing the
    /// arrays this model has. With `fill`, those that no part has are filled with zeros, which draws
    /// the same and keeps the arrays for the next time.
    fn append_faces(&mut self, parts: &[&Model], fill: bool) {
        fn gather<T: Copy + Default>(
            to: &mut Option<Arc<Vec<T>>>,
            parts: &[&Model],
            on: bool,
            mut value: impl FnMut(&Model, usize, usize) -> T,
        ) {
            if !on {
                *to = None;
                return;
            }
            let to = Arc::make_mut(to.get_or_insert_default());
            to.clear();
            let mut axes = 0;
            for model in parts {
                to.extend((0..model.faces.len()).map(|f| value(model, f, axes)));
                axes += model.axes.len();
            }
        }
        gather(&mut self.types, parts, fill || parts.iter().any(|m| m.types.is_some()), |m, f, axes| {
            let kind = get(&m.types, f);
            if kind & TEXTURED != 0 { kind.wrapping_add((axes << 2) as i16) } else { kind }
        });
        self.priority = Self::common_priority(parts);
        let mixed = Self::mixes_priorities(parts);
        gather(&mut self.priorities, parts, mixed, |m, f, _| m.priorities.as_ref().map_or(m.priority as u8, |p| p[f]));
        gather(&mut self.alpha, parts, fill || parts.iter().any(|m| m.alpha.is_some()), |m, f, _| get(&m.alpha, f));
        gather(&mut self.colours, parts, fill || parts.iter().any(|m| m.colours.is_some()), |m, f, _| get(&m.colours, f));
    }

    fn common_priority(parts: &[&Model]) -> i32 {
        parts.iter().find(|m| m.priorities.is_none()).map_or(-1, |m| m.priority)
    }

    /// Whether the faces of joined parts need priorities of their own.
    pub(crate) fn mixes_priorities(parts: &[&Model]) -> bool {
        let common = Self::common_priority(parts);
        parts.iter().any(|m| m.priorities.is_some() || m.priority != common)
    }

    /// Makes this model out of lit ones, so that they are drawn as a whole. Allocates only when it
    /// has to grow.
    pub(crate) fn assemble(&mut self, parts: &[&Model]) {
        self.append_faces(parts, true);
        for (to, from) in [(&mut self.x, (|m| &m.x) as fn(&Model) -> &Vec<i32>), (&mut self.y, |m| &m.y), (&mut self.z, |m| &m.z)] {
            let to = Arc::make_mut(to);
            to.clear();
            parts.iter().for_each(|m| to.extend_from_slice(from(m)));
        }
        for (to, from) in [(&mut self.faces, (|m| &m.faces) as fn(&Model) -> &Vec<[u16; 3]>), (&mut self.axes, |m| &m.axes)] {
            let to = Arc::make_mut(to);
            to.clear();
            let mut base = 0;
            for m in parts {
                to.extend(from(m).iter().map(|c| c.map(|i| i + base)));
                base += m.x.len() as u16;
            }
        }
        let shade = Arc::make_mut(&mut self.shade);
        shade.clear();
        parts.iter().for_each(|m| shade.extend_from_slice(&m.shade));
        self.raise = 0;
        self.fit_cylinder();
    }

    /// Sorts vertices and faces by label, which animation needs.
    pub(crate) fn prepare_anim(&mut self) {
        if let Some(labels) = self.vertex_labels.take() {
            self.vertex_groups = Some(Arc::new(Groups::new(&labels)));
        }
        if let Some(labels) = self.face_labels.take() {
            self.face_groups = Some(Arc::new(Groups::new(&labels)));
        }
    }

    pub(crate) fn rotate90(&mut self) {
        // (x, z) becomes (z, -x).
        edit(&mut self.x, |x| *x = -*x);
        std::mem::swap(&mut self.x, &mut self.z);
    }

    pub(crate) fn rotate_x(&mut self, angle: i32) {
        let turn = Turn::new(angle);
        for (y, z) in Arc::make_mut(&mut self.y).iter_mut().zip(Arc::make_mut(&mut self.z)) {
            (*z, *y) = turn.apply(*z, *y);
        }
    }

    pub(crate) fn translate(&mut self, x: i32, y: i32, z: i32) {
        for (axis, by) in [(&mut self.x, x), (&mut self.y, y), (&mut self.z, z)] {
            if by != 0 {
                edit(axis, |v| *v += by);
            }
        }
    }

    pub(crate) fn recolour(&mut self, from: u16, to: u16) {
        if let Some(colours) = &mut self.colours
            && colours.contains(&from)
        {
            edit(colours, |c| *c = if *c == from { to } else { *c });
        }
    }

    pub(crate) fn mirror(&mut self) {
        edit(&mut self.z, |z| *z = -*z);
        edit(&mut self.faces, |f| f.swap(0, 2));
    }

    /// Scales by 128ths.
    pub(crate) fn resize(&mut self, x: i32, y: i32, z: i32) {
        for (axis, by) in [(&mut self.x, x), (&mut self.y, y), (&mut self.z, z)] {
            if by != 128 {
                edit(axis, |v| *v = (*v as i64 * by as i64 / 128) as i32);
            }
        }
    }

    /// Lights the model on its own and readies it for drawing.
    pub(crate) fn light(&mut self, light: Light) {
        self.sum_normals(light);
        self.apply_light(light);
        self.fit_cylinder();
    }

    /// Prepares lighting that will take neighbouring models into account.
    pub(crate) fn light_later(&mut self, light: Light) {
        self.sum_normals(light);
        self.own_normals = Some(Arc::new(self.normals.clone()));
        self.fit_box();
    }

    /// Sums face normals per vertex, and lights the flat faces, which need no more than that.
    fn sum_normals(&mut self, light: Light) {
        let scale = light.scale();
        let flat_scale = scale + scale / 2;
        self.normals.resize(self.x.len(), Normal::default());
        let shade = Arc::make_mut(&mut self.shade);
        shade.clear();
        shade.resize(self.faces.len(), [0; 3]);
        for (f, corners) in self.faces.iter().enumerate() {
            let [a, b, c] = corners.map(|v| [self.x[v as usize], self.y[v as usize], self.z[v as usize]].map(i64::from));
            let [ab, ac] = [b, c].map(|p| [p[0] - a[0], p[1] - a[1], p[2] - a[2]]);
            let mut n = [ab[1] * ac[2] - ac[1] * ab[2], ab[2] * ac[0] - ac[2] * ab[0], ab[0] * ac[1] - ac[0] * ab[1]];
            while n.iter().any(|v| !(-8192..=8192).contains(v)) {
                n = n.map(|v| (v as i32 >> 1) as i64);
            }
            let length = (((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]) as f64).sqrt() as i64).max(1);
            let n = n.map(|v| (v * 256 / length) as i32);
            let kind = get(&self.types, f);
            if kind & FLAT == 0 {
                for v in corners {
                    let normal = &mut self.normals[*v as usize];
                    (0..3).for_each(|i| normal.sum[i] += n[i]);
                    normal.count += 1;
                }
            } else if let Some(colours) = &self.colours {
                shade[f][0] = lit(colours[f], light.level(n, flat_scale), kind);
            }
        }
    }

    /// Lights the smooth faces from the summed normals and drops what only lighting needs.
    pub(crate) fn apply_light(&mut self, light: Light) {
        let scale = light.scale();
        if let Some(colours) = &self.colours {
            let shade = Arc::make_mut(&mut self.shade);
            for (f, corners) in self.faces.iter().enumerate() {
                let kind = get(&self.types, f);
                if kind & FLAT == 0 {
                    shade[f] = corners.map(|v| {
                        let n = self.normals[v as usize];
                        lit(colours[f], light.level(n.sum, scale.wrapping_mul(n.count)), kind)
                    });
                }
            }
        }
        self.normals.clear();
        self.own_normals = None;
        self.vertex_labels = None;
        self.face_labels = None;
        if !self.types.iter().any(|t| t.iter().any(|k| k & TEXTURED != 0)) {
            self.colours = None;
        }
    }

    /// Moves each vertex by how much the ground there differs from the average of the corners.
    pub(crate) fn settle(&mut self, [sw, se, ne, nw]: [i32; 4]) {
        let level = (sw + se + ne + nw) / 4;
        for ((y, &x), &z) in Arc::make_mut(&mut self.y).iter_mut().zip(&*self.x).zip(&*self.z) {
            let south = sw + (se - sw) * (x + 64) / 128;
            let north = nw + (ne - nw) * (x + 64) / 128;
            *y += south + (north - south) * (z + 64) / 128 - level;
        }
        self.refit_height();
    }

    pub(crate) fn fit_cylinder(&mut self) {
        self.bounds = Bounds::cylinder(&self.x, &self.y, &self.z);
    }

    /// Measures the height again, for a model that only changed vertically.
    pub(crate) fn refit_height(&mut self) {
        (self.bounds.above, self.bounds.below) = extent(&self.y);
        self.bounds.fit_depth(0.99);
    }

    fn fit_box(&mut self) {
        let range = |v: &[i32], limit: i32| v.iter().fold((limit, -limit), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        let (above, below) = extent(&self.y);
        self.bounds = Bounds { above, below, radius: radius(&self.x, &self.z, 0.0), ..Default::default() };
        self.bounds.x = range(&self.x, 999_999);
        self.bounds.z = range(&self.z, 99_999);
        self.bounds.fit_depth(0.0);
    }
}

/// Greatest height above and below the origin.
fn extent(y: &[i32]) -> (i32, i32) {
    y.iter().fold((0, 0), |(above, below), &y| (above.max(-y), below.max(y)))
}

fn radius(x: &[i32], z: &[i32], round: f64) -> i32 {
    let square = |v: i32| v.wrapping_mul(v);
    let widest = x.iter().zip(z).fold(0, |most, (&x, &z)| square(x).wrapping_add(square(z)).max(most));
    ((widest as f64).sqrt() + round) as i32
}

impl Bounds {
    pub(crate) fn cylinder(x: &[i32], y: &[i32], z: &[i32]) -> Bounds {
        let (above, below) = extent(y);
        let mut bounds = Bounds { above, below, radius: radius(x, z, 0.99), ..Default::default() };
        bounds.fit_depth(0.99);
        bounds
    }

    fn fit_depth(&mut self, round: f64) {
        let square = |v: i32| v.wrapping_mul(v);
        let corner = |height: i32| ((square(self.radius).wrapping_add(square(height)) as f64).sqrt() + round) as i32;
        let (above, below) = (corner(self.above), corner(self.below));
        self.min_depth = above;
        self.max_depth = above + below;
    }
}
