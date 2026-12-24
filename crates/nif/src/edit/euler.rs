//! A rotation as three angles in degrees, about x, y and z, as NifSkope shows it (`Matrix::fromEuler` in its
//! niftypes.cpp). The matrix is row by row, as it is in the file.

/// The matrix of three angles. A quarter turn has whole numbers in it.
pub(super) fn matrix(angles: [f32; 3]) -> [f32; 9] {
    let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(|a| {
        let a = f64::from(a).rem_euclid(360.0);
        match a {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            a => a.to_radians().sin_cos(),
        }
    });
    let m = [
        cy * cz,
        -cy * sz,
        sy,
        sx * sy * cz + sz * cx,
        cx * cz - sx * sy * sz,
        -sx * cy,
        sx * sz - cx * sy * cz,
        cx * sy * sz + sx * cz,
        cx * cy,
    ];
    // -0 becomes 0.
    m.map(|v| (v + 0.0) as f32)
}

/// The angles of a matrix; None when it isn't a rotation alone (stretched, skewed, mirrored).
pub(super) fn angles(m: [f32; 9]) -> Option<[f32; 3]> {
    if m.iter().any(|v| v.is_nan()) {
        return None;
    }
    let m = m.map(f64::from);
    let row = |i: usize| [m[3 * i], m[3 * i + 1], m[3 * i + 2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    for i in 0..3 {
        for j in i..3 {
            let want = if i == j { 1.0 } else { 0.0 };
            if (dot(row(i), row(j)) - want).abs() > 1e-3 {
                return None;
            }
        }
    }
    let [a, b, c] = [row(0), row(1), row(2)];
    let cross = [
        b[1] * c[2] - b[2] * c[1],
        b[2] * c[0] - b[0] * c[2],
        b[0] * c[1] - b[1] * c[0],
    ];
    if dot(a, cross) < 0.0 {
        return None;
    }
    // The cosine of y, exact also where its sine is all but 1.
    let cy = m[5].hypot(m[8]);
    let y = m[2].atan2(cy);
    // At a pole x and z turn about the same axis, so x has it all. NifSkope has the wrong sign for y = -90.
    let xyz = match cy < 1e-6 {
        true => [(m[3] * m[2].signum()).atan2(m[4]), y, 0.0],
        false => {
            // z from what is left after x: near a pole x is mostly noise, and z has to make up for it.
            let x = (-m[5]).atan2(m[8]);
            let (s, c) = x.sin_cos();
            [x, y, (c * m[3] + s * m[6]).atan2(c * m[4] + s * m[7])]
        }
    };
    Some(xyz.map(|v| (v.to_degrees() + 0.0) as f32))
}
