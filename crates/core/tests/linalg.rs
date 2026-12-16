//! Port of src/core/__tests__/linalg.test.ts.
//!
//! `solve_dense` — Gaussian elimination with partial pivoting and the
//! near-singular pivot regularisation (a pivot below 1e-14 in magnitude is
//! replaced by ±1e-14, keeping its sign so the returned step direction is not
//! flipped for descent-direction consumers).

use openflume_core::math::DetMath;
use openflume_core::solver::linalg::{dot, mat_vec, mat_vec_trans, norm2, solve_dense};
use openflume_core::solver::matrix::Matrix;

/// vitest `toBeCloseTo(expected, digits)`: |a - b| < 10^-digits / 2.
fn close_to(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} not close to {b} ({digits} digits)"
    );
}

mod solve_dense_ {
    use super::*;

    #[test]
    fn solves_a_well_conditioned_system_exactly() {
        // A·x = b with x = [1, -2, 3]
        let a = vec![
            vec![4.0, 1.0, 0.0],
            vec![1.0, 3.0, -1.0],
            vec![0.0, -1.0, 2.0],
        ];
        let x = [1.0, -2.0, 3.0];
        let b = mat_vec(&Matrix::from_rows(&a), &x);
        let got = solve_dense(&Matrix::from_rows(&a), &b);
        for i in 0..3 {
            close_to(got[i], x[i], 10);
        }
    }

    #[test]
    fn pivots_rows_a_zero_diagonal_in_a_nonsingular_matrix_is_handled() {
        let a = vec![vec![0.0, 2.0], vec![3.0, 1.0]];
        let b = [4.0, 5.0]; // x = [1, 2]
        let got = solve_dense(&Matrix::from_rows(&a), &b);
        close_to(got[0], 1.0, 10);
        close_to(got[1], 2.0, 10);
    }

    #[test]
    fn returns_a_huge_but_finite_step_for_a_structurally_singular_row() {
        let a = vec![vec![1.0, 0.0], vec![0.0, 0.0]];
        let b = [1.0, 1.0];
        let got = solve_dense(&Matrix::from_rows(&a), &b);
        assert!(got.iter().all(|v| v.is_finite()));
        assert!(got[1].abs() > 1e10);
    }

    #[test]
    fn preserves_the_pivot_sign_under_regularisation() {
        // A tiny NEGATIVE pivot must yield a negative solution component: the
        // exact solution of -1e-20·x = 1 is x = -1e20, and the regularised
        // step must point the same way (previously it was flipped to +1e14).
        let neg = solve_dense(&Matrix::from_rows(&[vec![-1e-20]]), &[1.0]);
        assert!(neg[0] < 0.0);
        let pos = solve_dense(&Matrix::from_rows(&[vec![1e-20]]), &[1.0]);
        assert!(pos[0] > 0.0);
    }

    #[test]
    fn does_not_mutate_its_inputs() {
        let a = vec![vec![2.0, 1.0], vec![1.0, 3.0]];
        let b = [3.0, 4.0];
        solve_dense(&Matrix::from_rows(&a), &b);
        assert_eq!(a, vec![vec![2.0, 1.0], vec![1.0, 3.0]]);
        assert_eq!(b, [3.0, 4.0]);
    }

    #[test]
    fn a_nan_in_the_matrix_poisons_the_solution_instead_of_being_masked() {
        let got = solve_dense(
            &Matrix::from_rows(&[vec![f64::NAN, 1.0], vec![1.0, 1.0]]),
            &[1.0, 1.0],
        );
        assert!(got.iter().any(|v| v.is_nan()));
    }

    #[test]
    fn empty_system_gives_an_empty_solution() {
        assert!(solve_dense(&Matrix::default(), &[]).is_empty());
    }
}

mod vector_helpers {
    use super::*;

    #[test]
    fn norm2_dot_mat_vec_mat_vec_trans_agree_with_hand_values() {
        close_to(norm2(&[3.0, 4.0]), 5.0, 12);
        assert_eq!(dot(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]), 32.0);
        let m = vec![vec![1.0, 2.0], vec![3.0, 4.0]];
        assert_eq!(mat_vec(&Matrix::from_rows(&m), &[1.0, 1.0]), [3.0, 7.0]);
        assert_eq!(
            mat_vec_trans(&Matrix::from_rows(&m), &[1.0, 1.0]),
            [4.0, 6.0]
        );
    }
}
