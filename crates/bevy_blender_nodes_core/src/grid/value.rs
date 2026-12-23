//! Single grid values and the `OpenVDB` value arithmetic used by grid operations.

use super::sockets::Voxel;
use bevy_math::Vec3;

/// A single value of a grid's value type, such as a background value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridValue {
    /// Float value.
    Float(f32),
    /// Integer value.
    Int(i32),
    /// Boolean value.
    Bool(bool),
    /// Vector value.
    Vec3(Vec3),
}

/// Converts a [`GridValue`] with a [`Voxel`] conversion.
macro_rules! convert_value {
    ($value:expr, $f:path) => {
        match $value {
            GridValue::Float(v) => $f(v),
            GridValue::Int(v) => $f(v),
            GridValue::Bool(v) => $f(v),
            GridValue::Vec3(v) => $f(v),
        }
    };
}

impl GridValue {
    /// The value as a float, converted like Blender's implicit conversions.
    #[must_use]
    pub fn as_f32(self) -> f32 {
        convert_value!(self, Voxel::to_float)
    }

    /// The value as an integer.
    #[must_use]
    pub fn as_i32(self) -> i32 {
        convert_value!(self, Voxel::to_int)
    }

    /// The value as a boolean.
    #[must_use]
    pub fn as_bool(self) -> bool {
        convert_value!(self, Voxel::to_bool)
    }

    /// The value as a vector.
    #[must_use]
    pub fn as_vec3(self) -> Vec3 {
        convert_value!(self, Voxel::to_vec3)
    }
}

/// Voxel arithmetic with `OpenVDB`'s semantics for each value type.
pub(super) trait VoxelMath: Voxel + PartialEq + Default {
    /// Whether `prune` keeps a constant node's first value instead of its median.
    const KEEPS_FIRST: bool = false;
    /// `math::negative`: arithmetic negation, logical not for booleans.
    fn negative(self) -> Self;
    /// `math::isApproxEqual` with the default tolerance.
    fn approx_eq(self, other: Self) -> bool;
    /// `operator<`, lexicographic for vectors.
    fn less(self, other: Self) -> bool;
    /// `(self - other) > tolerance`, lexicographic for vectors.
    fn exceeds(self, other: Self, tolerance: Self) -> bool;
    /// The value converted from a [`GridValue`].
    fn from_value(value: GridValue) -> Self;
}

impl VoxelMath for f32 {
    fn negative(self) -> Self {
        -self
    }
    fn approx_eq(self, other: Self) -> bool {
        (self - other).abs() <= 1e-8
    }
    fn less(self, other: Self) -> bool {
        self < other
    }
    fn exceeds(self, other: Self, tolerance: Self) -> bool {
        self - other > tolerance
    }
    fn from_value(value: GridValue) -> Self {
        value.as_f32()
    }
}

impl VoxelMath for i32 {
    fn negative(self) -> Self {
        self.wrapping_neg()
    }
    fn approx_eq(self, other: Self) -> bool {
        self == other
    }
    fn less(self, other: Self) -> bool {
        self < other
    }
    fn exceeds(self, other: Self, tolerance: Self) -> bool {
        self.wrapping_sub(other) > tolerance
    }
    fn from_value(value: GridValue) -> Self {
        value.as_i32()
    }
}

impl VoxelMath for bool {
    const KEEPS_FIRST: bool = true;
    fn negative(self) -> Self {
        !self
    }
    fn approx_eq(self, other: Self) -> bool {
        self == other
    }
    fn less(self, other: Self) -> bool {
        !self & other
    }
    fn exceeds(self, other: Self, _tolerance: Self) -> bool {
        self != other
    }
    fn from_value(value: GridValue) -> Self {
        value.as_bool()
    }
}

/// `Tuple` ordering: the first component that differs decides.
#[allow(clippy::float_cmp)] // `Tuple` compares components exactly.
fn lexicographic_less(a: Vec3, b: Vec3) -> bool {
    for i in 0..2 {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
    }
    a[2] < b[2]
}

impl VoxelMath for Vec3 {
    fn negative(self) -> Self {
        -self
    }
    fn approx_eq(self, other: Self) -> bool {
        // `Vec3::eq`: relative or absolute equality per component with 1e-7.
        (0..3).all(|i| {
            let (a, b) = (self[i], other[i]);
            let diff = (a - b).abs();
            diff <= 1e-7 || diff <= 1e-7 * a.abs().max(b.abs())
        })
    }
    fn less(self, other: Self) -> bool {
        lexicographic_less(self, other)
    }
    fn exceeds(self, other: Self, tolerance: Self) -> bool {
        lexicographic_less(tolerance, self - other)
    }
    fn from_value(value: GridValue) -> Self {
        value.as_vec3()
    }
}
