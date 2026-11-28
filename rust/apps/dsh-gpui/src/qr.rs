//! QR Code byte-mode encoder used by the native remote-login card.
//!
//! Implements the QR Model 2 construction algorithm (MIT-licensed Project Nayuki
//! algorithmic contract) for byte segments at error-correction level M,
//! including automatic mask selection.

const ECC_CODEWORDS_M: [usize; 41] = [
    0, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28,
    28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
];
const ECC_BLOCKS_M: [usize; 41] = [
    0, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23,
    25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49,
];

fn raw_data_modules(version: usize) -> usize {
    let mut result = (16 * version + 128) * version + 64;
    if version >= 2 {
        let num_align = version / 7 + 2;
        result -= (25 * num_align - 10) * num_align - 55;
        if version >= 7 {
            result -= 36;
        }
    }
    result
}

fn data_codewords(version: usize) -> usize {
    raw_data_modules(version) / 8 - ECC_CODEWORDS_M[version] * ECC_BLOCKS_M[version]
}

fn append_bits(bits: &mut Vec<bool>, value: usize, len: usize) {
    for index in (0..len).rev() {
        bits.push((value >> index) & 1 != 0);
    }
}

fn rs_multiply(x: u8, y: u8) -> u8 {
    let mut z = 0u16;
    for index in (0..8).rev() {
        z = (z << 1) ^ if z & 0x80 != 0 { 0x11D } else { 0 };
        if (y >> index) & 1 != 0 {
            z ^= u16::from(x);
        }
    }
    z as u8
}

fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut result = vec![0u8; degree - 1];
    result.push(1);
    let mut root = 1u8;
    for _ in 0..degree {
        for index in 0..result.len() {
            result[index] = rs_multiply(result[index], root);
            if index + 1 < result.len() {
                result[index] ^= result[index + 1];
            }
        }
        root = rs_multiply(root, 2);
    }
    result
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut result = vec![0u8; divisor.len()];
    for byte in data {
        let factor = byte ^ result.remove(0);
        result.push(0);
        for (index, coefficient) in divisor.iter().enumerate() {
            result[index] ^= rs_multiply(*coefficient, factor);
        }
    }
    result
}

struct Matrix {
    size: usize,
    modules: Vec<Vec<bool>>,
    function: Vec<Vec<bool>>,
}

impl Matrix {
    fn new(version: usize) -> Self {
        let size = version * 4 + 17;
        Self {
            size,
            modules: vec![vec![false; size]; size],
            function: vec![vec![false; size]; size],
        }
    }

    fn set_function(&mut self, x: usize, y: usize, dark: bool) {
        self.modules[y][x] = dark;
        self.function[y][x] = true;
    }

    fn finder(&mut self, x: usize, y: usize) {
        for dy in -4isize..=4 {
            for dx in -4isize..=4 {
                let xx = x as isize + dx;
                let yy = y as isize + dy;
                if xx >= 0 && yy >= 0 && xx < self.size as isize && yy < self.size as isize {
                    let distance = dx.abs().max(dy.abs());
                    self.set_function(xx as usize, yy as usize, distance != 2 && distance != 4);
                }
            }
        }
    }

    fn alignment(&mut self, x: usize, y: usize) {
        for dy in -2isize..=2 {
            for dx in -2isize..=2 {
                self.set_function(
                    (x as isize + dx) as usize,
                    (y as isize + dy) as usize,
                    dx.abs().max(dy.abs()) != 1,
                );
            }
        }
    }

    fn format_bits(&mut self, mask: usize) {
        // Error-correction level M has format bits 0.
        let data = mask;
        let mut remainder = data;
        for _ in 0..10 {
            remainder = (remainder << 1) ^ if remainder & 0x200 != 0 { 0x537 } else { 0 };
        }
        let bits = ((data << 10) | remainder) ^ 0x5412;
        let bit = |index: usize| (bits >> index) & 1 != 0;
        for index in 0..=5 {
            self.set_function(8, index, bit(index));
        }
        self.set_function(8, 7, bit(6));
        self.set_function(8, 8, bit(7));
        self.set_function(7, 8, bit(8));
        for index in 9..15 {
            self.set_function(14 - index, 8, bit(index));
        }
        for index in 0..8 {
            self.set_function(self.size - 1 - index, 8, bit(index));
        }
        for index in 8..15 {
            self.set_function(8, self.size - 15 + index, bit(index));
        }
        self.set_function(8, self.size - 8, true);
    }

    fn version_bits(&mut self, version: usize) {
        if version < 7 {
            return;
        }
        let mut remainder = version;
        for _ in 0..12 {
            remainder = (remainder << 1) ^ if remainder & 0x800 != 0 { 0x1F25 } else { 0 };
        }
        let bits = (version << 12) | remainder;
        for index in 0..18 {
            let color = (bits >> index) & 1 != 0;
            let a = self.size - 11 + index % 3;
            let b = index / 3;
            self.set_function(a, b, color);
            self.set_function(b, a, color);
        }
    }

    fn function_patterns(&mut self, version: usize) {
        for index in 0..self.size {
            self.set_function(6, index, index % 2 == 0);
            self.set_function(index, 6, index % 2 == 0);
        }
        self.finder(3, 3);
        self.finder(self.size - 4, 3);
        self.finder(3, self.size - 4);
        if version != 1 {
            let count = version / 7 + 2;
            let step = if version == 32 {
                26
            } else {
                ((version * 4 + 4) as f64 / (count * 2 - 2) as f64).ceil() as usize * 2
            };
            let mut positions = vec![6];
            let mut pos = self.size - 7;
            while positions.len() < count {
                positions.insert(1, pos);
                pos = pos.saturating_sub(step);
            }
            for (i, x) in positions.iter().enumerate() {
                for (j, y) in positions.iter().enumerate() {
                    let overlaps = (i == 0 && j == 0)
                        || (i == 0 && j == count - 1)
                        || (i == count - 1 && j == 0);
                    if !overlaps {
                        self.alignment(*x, *y);
                    }
                }
            }
        }
        self.format_bits(0);
        self.version_bits(version);
    }

    fn draw_codewords(&mut self, data: &[u8]) {
        let mut bit_index = 0usize;
        let mut right = self.size - 1;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for vert in 0..self.size {
                for column in 0..2 {
                    let x = right - column;
                    let upward = (right + 1) & 2 == 0;
                    let y = if upward { self.size - 1 - vert } else { vert };
                    if !self.function[y][x] && bit_index < data.len() * 8 {
                        self.modules[y][x] = (data[bit_index / 8] >> (7 - bit_index % 8)) & 1 != 0;
                        bit_index += 1;
                    }
                }
            }
            if right < 2 {
                break;
            }
            right -= 2;
        }
    }

    fn apply_mask(&mut self, mask: usize) {
        for y in 0..self.size {
            for x in 0..self.size {
                let invert = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    7 => ((x + y) % 2 + x * y % 3) % 2 == 0,
                    _ => unreachable!(),
                };
                if !self.function[y][x] && invert {
                    self.modules[y][x] = !self.modules[y][x];
                }
            }
        }
    }

    fn finder_add_history(run_length: usize, history: &mut [usize; 7], size: usize) {
        let mut length = run_length;
        if history[0] == 0 {
            length += size;
        }
        history.rotate_right(1);
        history[0] = length;
    }

    fn finder_count_patterns(history: &[usize; 7]) -> usize {
        let n = history[1];
        let core =
            n > 0 && history[2] == n && history[3] == n * 3 && history[4] == n && history[5] == n;
        usize::from(core && history[0] >= n * 4 && history[6] >= n)
            + usize::from(core && history[6] >= n * 4 && history[0] >= n)
    }

    fn finder_terminate_and_count(
        dark: bool,
        mut run_length: usize,
        history: &mut [usize; 7],
        size: usize,
    ) -> usize {
        if dark {
            Self::finder_add_history(run_length, history, size);
            run_length = 0;
        }
        run_length += size;
        Self::finder_add_history(run_length, history, size);
        Self::finder_count_patterns(history)
    }

    fn penalty_score(&self) -> usize {
        let mut result = 0usize;
        for horizontal in [true, false] {
            for outer in 0..self.size {
                let mut run_color = false;
                let mut run_length = 0usize;
                let mut history = [0usize; 7];
                for inner in 0..self.size {
                    let color = if horizontal {
                        self.modules[outer][inner]
                    } else {
                        self.modules[inner][outer]
                    };
                    if color == run_color {
                        run_length += 1;
                        if run_length == 5 {
                            result += 3;
                        } else if run_length > 5 {
                            result += 1;
                        }
                    } else {
                        Self::finder_add_history(run_length, &mut history, self.size);
                        if !run_color {
                            result += Self::finder_count_patterns(&history) * 40;
                        }
                        run_color = color;
                        run_length = 1;
                    }
                }
                result += Self::finder_terminate_and_count(
                    run_color,
                    run_length,
                    &mut history,
                    self.size,
                ) * 40;
            }
        }
        for y in 0..self.size - 1 {
            for x in 0..self.size - 1 {
                let color = self.modules[y][x];
                if color == self.modules[y][x + 1]
                    && color == self.modules[y + 1][x]
                    && color == self.modules[y + 1][x + 1]
                {
                    result += 3;
                }
            }
        }
        let dark = self
            .modules
            .iter()
            .flatten()
            .filter(|color| **color)
            .count();
        let total = self.size * self.size;
        let deviation = (dark * 20).abs_diff(total * 10);
        result += (deviation.div_ceil(total)).saturating_sub(1) * 10;
        result
    }
}

fn add_ecc_and_interleave(version: usize, data: &[u8]) -> Vec<u8> {
    let num_blocks = ECC_BLOCKS_M[version];
    let block_ecc_len = ECC_CODEWORDS_M[version];
    let raw_codewords = raw_data_modules(version) / 8;
    let num_short_blocks = num_blocks - raw_codewords % num_blocks;
    let short_block_len = raw_codewords / num_blocks;
    let divisor = rs_divisor(block_ecc_len);
    let mut blocks = Vec::with_capacity(num_blocks);
    let mut offset = 0usize;
    for block_index in 0..num_blocks {
        let data_len =
            short_block_len - block_ecc_len + usize::from(block_index >= num_short_blocks);
        let mut data_block = data[offset..offset + data_len].to_vec();
        offset += data_len;
        let ecc = rs_remainder(&data_block, &divisor);
        if block_index < num_short_blocks {
            data_block.push(0);
        }
        data_block.extend(ecc);
        blocks.push(data_block);
    }
    let mut result = Vec::with_capacity(raw_codewords);
    for index in 0..blocks[0].len() {
        for (block_index, block) in blocks.iter().enumerate() {
            if index != short_block_len - block_ecc_len || block_index >= num_short_blocks {
                result.push(block[index]);
            }
        }
    }
    result
}

/// Encode UTF-8 text as a byte-mode QR matrix without the quiet zone.
/// Returns `None` when the input exceeds the version-40 byte capacity.
pub(crate) fn encode_qr_modules(text: &str) -> Option<Vec<Vec<bool>>> {
    let bytes = text.as_bytes();
    let mut version = 0usize;
    let mut data_used_bits = 0usize;
    for candidate in 1..=40usize {
        let length_bits = if candidate <= 9 { 8 } else { 16 };
        let used = 4 + length_bits + bytes.len() * 8;
        if used <= data_codewords(candidate) * 8 {
            version = candidate;
            data_used_bits = used;
            break;
        }
    }
    if version == 0 {
        return None;
    }

    let mut bits = Vec::with_capacity(data_used_bits + 32);
    append_bits(&mut bits, 0b0100, 4);
    append_bits(&mut bits, bytes.len(), if version <= 9 { 8 } else { 16 });
    for byte in bytes {
        append_bits(&mut bits, usize::from(*byte), 8);
    }
    let capacity_bits = data_codewords(version) * 8;
    let terminator_bits = (capacity_bits - bits.len()).min(4);
    append_bits(&mut bits, 0, terminator_bits);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut pad = 0xECusize;
    while bits.len() < capacity_bits {
        append_bits(&mut bits, pad, 8);
        pad ^= 0xEC ^ 0x11;
    }
    let mut data = vec![0u8; bits.len() / 8];
    for (index, bit) in bits.iter().enumerate() {
        if *bit {
            data[index / 8] |= 1 << (7 - index % 8);
        }
    }

    let mut matrix = Matrix::new(version);
    matrix.function_patterns(version);
    let codewords = add_ecc_and_interleave(version, &data);
    matrix.draw_codewords(&codewords);
    let mut best_mask = 0usize;
    let mut best_penalty = usize::MAX;
    for mask in 0..8usize {
        matrix.apply_mask(mask);
        matrix.format_bits(mask);
        let penalty = matrix.penalty_score();
        if penalty < best_penalty {
            best_mask = mask;
            best_penalty = penalty;
        }
        matrix.apply_mask(mask);
    }
    matrix.apply_mask(best_mask);
    matrix.format_bits(best_mask);
    Some(matrix.modules)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_version_one_matrix_with_finder_patterns() {
        let modules = encode_qr_modules("https://a").unwrap();
        assert_eq!(modules.len(), 21);
        assert!(modules[0][0] && modules[0][6] && modules[6][0]);
        assert!(!modules[0][7]);
        assert!(modules[13][8]);
    }

    #[test]
    fn rejects_overlong_input() {
        assert!(encode_qr_modules(&"x".repeat(4_096)).is_none());
    }
}
