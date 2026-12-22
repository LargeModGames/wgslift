//! Where each uniform is in a buffer, as a compiler reported it.

use crate::case::{Scalar, Uniform};

/// One scalar, vector or matrix in a uniform buffer, or an array of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Leaf {
    /// The path from the source, such as `lights[1].color`.
    pub path: String,
    pub offset: u32,
    pub scalar: Scalar,
    /// The rows and columns in HLSL. A vector is one row.
    pub rows: u32,
    pub columns: u32,
    /// The array length; 1 for a plain value.
    pub count: u32,
    /// The bytes from one array element to the next.
    pub array_stride: u32,
    /// The bytes from one stored vector of a matrix to the next.
    pub vector_stride: u32,
    /// Each stored vector holds a column.
    pub column_major: bool,
    /// The shader reads it, as far as the compiler says.
    pub used: bool,
    /// The end of its registers. FXC can give the last ones, which the shader does not
    /// read, to another uniform.
    pub end: u32,
}

impl Leaf {
    /// The offset of a component, counted row by row and element by element.
    fn at(&self, component: u32) -> u32 {
        let per_element = self.rows * self.columns;
        let (element, rest) = (component / per_element, component % per_element);
        let (row, column) = (rest / self.columns, rest % self.columns);
        let (vector, lane) = if self.column_major {
            (column, row)
        } else {
            (row, column)
        };
        self.offset + element * self.array_stride + vector * self.vector_stride + lane * 4
    }
}

/// Writes the uniforms of a case at the reported offsets. A uniform that the
/// compiler removed is skipped. One that the shader reads needs a value.
pub fn write(size: u32, leaves: &[Leaf], uniforms: &[Uniform]) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0; size as usize];
    for leaf in leaves {
        let Some(uniform) = uniforms.iter().find(|u| u.name == leaf.path) else {
            if leaf.used {
                return Err(format!("the case has no value for uniform `{}`", leaf.path));
            }
            continue;
        };
        let components = leaf.rows * leaf.columns * leaf.count;
        for (i, &word) in (0..components).zip(&uniform.words) {
            let word = uniform.scalar.convert(word, leaf.scalar);
            let at = leaf.at(i) as usize;
            // A compiler can cut the unused end of an array.
            if at + 4 <= leaf.end as usize
                && let Some(slot) = bytes.get_mut(at..at + 4)
            {
                slot.copy_from_slice(&word.to_le_bytes());
            }
        }
        if (uniform.words.len() as u32) < components {
            return Err(format!(
                "uniform `{}` has {} values for {components} components",
                leaf.path,
                uniform.words.len()
            ));
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(column_major: bool) -> Leaf {
        Leaf {
            path: "m".to_string(),
            offset: 16,
            scalar: Scalar::F32,
            rows: 2,
            columns: 3,
            count: 2,
            array_stride: if column_major { 48 } else { 32 },
            vector_stride: 16,
            column_major,
            used: true,
            end: u32::MAX,
        }
    }

    fn uniform(count: i32) -> Uniform {
        Uniform {
            name: "m".to_string(),
            scalar: Scalar::I32,
            words: (0..count).map(i32::cast_unsigned).collect(),
        }
    }

    fn word(bytes: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
    }

    #[test]
    fn a_matrix_array_is_written_by_its_major_order() {
        let rows = write(80, &[leaf(false)], &[uniform(12)]).expect("a value");
        assert_eq!(word(&rows, 16 + 16 + 4), 4.0);
        assert_eq!(word(&rows, 16 + 32), 6.0);
        let columns = write(112, &[leaf(true)], &[uniform(12)]).expect("a value");
        assert_eq!(word(&columns, 16 + 16 + 4), 4.0);
        assert_eq!(word(&columns, 16 + 4), 3.0);
        assert_eq!(word(&columns, 16 + 48 + 32), 8.0);
    }

    #[test]
    fn a_missing_value_is_an_error_only_for_a_used_uniform() {
        assert!(write(80, &[leaf(false)], &[]).is_err());
        assert!(write(80, &[leaf(false)], &[uniform(11)]).is_err());
        let unused = Leaf {
            used: false,
            ..leaf(false)
        };
        assert!(write(80, &[unused], &[]).is_ok());
    }
}
