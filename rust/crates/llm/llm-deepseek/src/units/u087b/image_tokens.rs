//! DeepSeek vision-token accounting and deterministic request-image geometry.

const PATCH_SIZE: u64 = 14;
const DOWNSAMPLE_RATIO: u64 = 3;
const MAX_IMAGE_TOKENS: u64 = 1024;
const MIN_PIXELS: u64 = 544 * 544;
const CELL_SIZE: u64 = PATCH_SIZE * DOWNSAMPLE_RATIO;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectedDimensions {
    pub width: u64,
    pub height: u64,
}

fn int_div(value: u64, divisor: u64) -> u64 {
    value / divisor
}
fn ceil_div(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor)
}

/// Aspect-preserving integer dimensions within total-pixel and side limits;
/// small images are not enlarged.
pub fn request_image_dimensions(
    width: u64,
    height: u64,
    max_pixels: u64,
    max_width: Option<u64>,
    max_height: Option<u64>,
) -> ProjectedDimensions {
    let scale = (1.0f64)
        .min((max_pixels as f64 / (width as f64 * height as f64)).sqrt())
        .min(
            max_width
                .map(|v| v as f64 / width as f64)
                .unwrap_or(f64::INFINITY),
        )
        .min(
            max_height
                .map(|v| v as f64 / height as f64)
                .unwrap_or(f64::INFINITY),
        );
    if scale == 1.0 {
        return ProjectedDimensions { width, height };
    }
    if width >= height {
        let mut projected_width = ((width as f64 * scale).floor() as u64).max(1);
        let mut projected_height =
            ((projected_width as f64 * height as f64 / width as f64).round() as u64).max(1);
        while projected_width * projected_height > max_pixels && projected_width > 1 {
            projected_width -= 1;
            projected_height =
                ((projected_width as f64 * height as f64 / width as f64).round() as u64).max(1);
        }
        ProjectedDimensions {
            width: projected_width,
            height: projected_height,
        }
    } else {
        let mut projected_height = ((height as f64 * scale).floor() as u64).max(1);
        let mut projected_width =
            ((projected_height as f64 * width as f64 / height as f64).round() as u64).max(1);
        while projected_width * projected_height > max_pixels && projected_height > 1 {
            projected_height -= 1;
            projected_width =
                ((projected_height as f64 * width as f64 / height as f64).round() as u64).max(1);
        }
        ProjectedDimensions {
            width: projected_width,
            height: projected_height,
        }
    }
}

/// Aspect-preserving dimensions with an exact long edge, rounded like an encoder resize.
pub fn long_edge_dimensions(width: u64, height: u64, long_edge: u64) -> ProjectedDimensions {
    if long_edge >= width.max(height) {
        return ProjectedDimensions { width, height };
    }
    if width >= height {
        ProjectedDimensions {
            width: long_edge,
            height: ((long_edge as f64 * height as f64 / width as f64).round() as u64).max(1),
        }
    } else {
        ProjectedDimensions {
            width: ((long_edge as f64 * width as f64 / height as f64).round() as u64).max(1),
            height: long_edge,
        }
    }
}

fn grid_tokens(grid_height: u64, grid_width: u64) -> u64 {
    grid_height * (grid_width + 1) + 2
}
fn grid_cells(padded_length: u64) -> u64 {
    ceil_div(int_div(padded_length, PATCH_SIZE), DOWNSAMPLE_RATIO)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GridResize {
    grid_height: u64,
    grid_width: u64,
    best_height: u64,
    best_width: u64,
    num_tokens: u64,
}

/// Solve the largest grid within `budget` tokens preserving the aspect ratio.
fn solve_resize_ratio(height: u64, width: u64, budget: u64) -> GridResize {
    let aspect = height as f64 / width as f64;
    let ideal_grid_width = ((budget - 2) as f64 / aspect + 0.25).sqrt() - 0.5;
    let ideal_grid_height = ideal_grid_width * aspect;
    let (best_width, best_height) = if ideal_grid_width < 1.0 {
        let solved_grid_width = 1u64;
        let solved_grid_height = (budget - 2) / (solved_grid_width + 1);
        (
            solved_grid_width * CELL_SIZE,
            solved_grid_height * CELL_SIZE,
        )
    } else if ideal_grid_height < 1.0 {
        let solved_grid_height = 1u64;
        let solved_grid_width = (budget - 2) / solved_grid_height - 1;
        (
            solved_grid_width * CELL_SIZE,
            solved_grid_height * CELL_SIZE,
        )
    } else {
        let solved_grid_width = ideal_grid_width.trunc() as u64;
        let solved_grid_height = ideal_grid_height.trunc() as u64;
        let scale = (solved_grid_width as f64 * CELL_SIZE as f64 / width as f64)
            .min(solved_grid_height as f64 * CELL_SIZE as f64 / height as f64);
        (
            ((width as f64 * scale / PATCH_SIZE as f64).trunc() as u64) * PATCH_SIZE,
            ((height as f64 * scale / PATCH_SIZE as f64).trunc() as u64) * PATCH_SIZE,
        )
    };
    let grid_height = grid_cells(best_height);
    let grid_width = grid_cells(best_width);
    GridResize {
        grid_height,
        grid_width,
        best_height,
        best_width,
        num_tokens: grid_tokens(grid_height, grid_width),
    }
}

fn safe_resize(height: u64, width: u64, padded_height: u64, padded_width: u64) -> GridResize {
    let grid_height = grid_cells(padded_height);
    let grid_width = grid_cells(padded_width);
    let direct = GridResize {
        grid_height,
        grid_width,
        best_height: padded_height,
        best_width: padded_width,
        num_tokens: grid_tokens(grid_height, grid_width),
    };
    if direct.num_tokens <= MAX_IMAGE_TOKENS {
        return direct;
    }
    solve_resize_ratio(height, width, MAX_IMAGE_TOKENS)
}

fn resize_once(width: u64, height: u64) -> GridResize {
    let mut scaled_width = width;
    let mut scaled_height = height;
    let pixels = scaled_width * scaled_height;
    if pixels < MIN_PIXELS && pixels > 0 {
        let scale = (MIN_PIXELS as f64 / pixels as f64).sqrt();
        scaled_width = (scaled_width as f64 * scale).trunc() as u64;
        scaled_height = (scaled_height as f64 * scale).trunc() as u64;
    }
    let padded_width = ceil_div(scaled_width, PATCH_SIZE) * PATCH_SIZE;
    let padded_height = ceil_div(scaled_height, PATCH_SIZE) * PATCH_SIZE;
    safe_resize(scaled_height, scaled_width, padded_height, padded_width)
}

/// Dimensions the harness sends so the provider keeps the whole image.
pub fn deep_seek_request_image_dimensions(width: u64, height: u64) -> ProjectedDimensions {
    let padded_width = ceil_div(width, PATCH_SIZE) * PATCH_SIZE;
    let padded_height = ceil_div(height, PATCH_SIZE) * PATCH_SIZE;
    if grid_tokens(grid_cells(padded_height), grid_cells(padded_width)) <= MAX_IMAGE_TOKENS {
        return ProjectedDimensions { width, height };
    }
    let solved = solve_resize_ratio(height, width, MAX_IMAGE_TOKENS);
    long_edge_dimensions(
        width,
        height,
        if width >= height {
            solved.best_width
        } else {
            solved.best_height
        },
    )
}

/// Vision tokens DeepSeek charges for one request image of the given dimensions.
pub fn deep_seek_image_tokens(width: u64, height: u64) -> u64 {
    let mut result = resize_once(width, height);
    for _ in 1..10 {
        let next = resize_once(result.best_width, result.best_height);
        if next == result {
            return result.num_tokens;
        }
        result = next;
    }
    panic!("deepseek image tokens: resize did not converge for {width}x{height}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_token_examples_are_bounded() {
        assert_eq!(
            deep_seek_image_tokens(1, 1),
            grid_tokens(
                grid_cells(546 / PATCH_SIZE * PATCH_SIZE),
                grid_cells(546 / PATCH_SIZE * PATCH_SIZE)
            )
        );
        assert!(deep_seek_image_tokens(4096, 4096) <= MAX_IMAGE_TOKENS);
        assert_eq!(
            deep_seek_request_image_dimensions(100, 100),
            ProjectedDimensions {
                width: 100,
                height: 100
            }
        );
    }
}
