#!/bin/sh
# Daily checks: sh scripts/verify.sh [source|prebuilt]
# Only an explicit --extended selects integration trials and measurements.
set -eu
cd "$(dirname "$0")/.."
extended=false
if [ "${1-}" = --extended ]; then
    extended=true
    shift
else
    export CARGO_NET_OFFLINE=true
    if [ "$#" -gt 1 ]; then
        echo 'Daily checks do not collect measurements. Review the extended suite first.' >&2
        exit 2
    fi
fi
case "$#" in 0) mode=source;; 1|2) mode=$1;; *) exit 2;; esac
case "$mode" in source|prebuilt) ;; *) echo 'Use source or prebuilt' >&2; exit 2;; esac
out=""
if [ "$#" -eq 2 ]; then
    out=$2
    mkdir -- "$out"
fi
measure() {
    if [ -n "$out" ]; then
        (set -C; python3 "scripts/$1.py" > "$out/$2.json")
        cat "$out/$2.json"
    else
        python3 "scripts/$1.py"
    fi
}
check_dependencies() {
    # Inspect the graph a library consumer builds. Tests can use SQLite.
    deps=$(cargo tree --locked --offline -p mica-runtime --no-default-features \
        --edges normal,build --prefix none --format '{p}')
    if ! printf '%s\n' "$deps" | grep -q '^mica-engine '; then
        echo 'Missing language engine in the embedded library' >&2
        return 1
    fi
    if printf '%s\n' "$deps" | grep -E '^(clap|rusqlite|libsqlite3-sys) ' >&2; then
        echo 'Unexpected CLI dependency in the embedded library' >&2
        return 1
    fi
    if [ "${MICA_SYSTEM_SQLITE:-0}" = 1 ]; then
        features=$(cargo tree --locked --offline -p mica-runtime --no-default-features \
            --features cli-base --edges normal,build --prefix none --format '{p} {f}')
        if printf '%s\n' "$features" | grep '^libsqlite3-sys .*bundled' >&2; then
            echo 'Unexpected bundled SQLite in the system build' >&2
            return 1
        fi
    fi
    python3 scripts/notices.py | cmp - THIRD_PARTY_NOTICES.txt
}
parallel=false
case "$mode" in
  source)
    # Use the same SQLite choice for the Rust tests and the release binary.
    case "${MICA_SYSTEM_SQLITE:-0}" in
        0) set -- ;;
        1) set -- --no-default-features --features cli-base ;;
        *) echo 'MICA_SYSTEM_SQLITE must be 0 or 1' >&2; exit 2 ;;
    esac
    if [ "$extended" = false ] && [ "${MICA_TEST_SERIAL:-0}" != 1 ]; then
        # Both checks only read sources and metadata. Join before Clippy
        # starts any build, even if formatting fails.
        parallel=true
        check_dependencies &
        notices_pid=$!
        format_status=0
        cargo fmt --all --check || format_status=$?
        wait "$notices_pid"
        if [ "$format_status" -ne 0 ]; then exit "$format_status"; fi
    else
        cargo fmt --all --check
    fi
    cargo clippy --locked --all-targets "$@" -- -D warnings
    if [ "$extended" = true ]; then
        cargo test --locked "$@"
        cargo test --locked --bin mica "$@" -- --ignored --exact protocol::tests::slow_client_does_not_block_other_sessions
    else (
        # Keep the test profile overrides out of the release build.
        if [ -z "${CARGO_PROFILE_TEST_DEBUG+x}" ]; then
            set -- "$@" \
                --config 'profile.test.package.mica-engine.debug="line-tables-only"' \
                --config 'profile.test.package.mica-runtime.debug="line-tables-only"'
        fi
        # Name the daily cases so new integration tests cannot join by discovery.
        cargo test --locked --lib --bin mica \
            -p mica-engine -p mica-runtime "$@" -- --exact --test-threads=4 \
            tests::reuse_on_independent_inputs tests::reports_and_waits tests::decision::rejected_change_keeps_previous_rule \
            tests::short_review_waits_for_the_checked_report tests::short_review_rejects_live_rows_and_extra_steps \
            tests::rank_once_across_parts tests::parts_keep_boundaries_and_share_identity_checks tests::approved_list_binds_names_order_and_bytes \
            tests::counted_selection_distinguishes_empty_from_missing tests::counted_parts_check_each_end_before_delivery \
            tests::counted_rows_survive_every_read_boundary \
            tests::check_filtered_rows_and_group_names \
            tests::bind_checked_rules_without_reparsing tests::bind_only_scalar_operands tests::bound_criteria_must_fit_the_report \
            tests::check_exact_arguments_before_binding tests::approve_a_report_before_choosing_its_consumer \
            tests::approve_inline_arguments_by_digest_before_binding \
            plan::tests::conditions_belong_to_fields tests::charge_and_duration_must_match_on_one_row tests::trace_billed_calls_in_one_stage \
            tests::declared_fields_locate_the_script_error tests::named_key_agrees_with_text_filters tests::field_check::check_rules_before_opening_input \
            tests::report_spec_distinguishes_rankings tests::quote_only_wide_integer_results tests::field_check::check_ranking_before_opening_input \
            tests::declared_integer_output_survives_handoffs \
            tests::digest_binds_report_output tests::digest_binds_selection_output \
            tests::program_digest_keeps_exact_wide_bounds \
            tests::reject_output_changes_before_reading \
            request::tests::request_keys_match_approved_files_and_parts request::tests::review_covers_the_report_and_reply \
            request::tests::positions_are_a_checked_reply_mode request::tests::positions_bind_the_delivered_list \
            request::tests::confirmation_matches_the_saved_choice \
            request::tests::review_keys_use_names_and_exact_types request::tests::review_keys_reject_ambiguous_lists \
            request::tests::selected_mean_survives_share_resolution request::tests::selected_mean_checks_wide_signed_operands \
            request::tests::selected_ranges_follow_approved_bindings request::tests::selected_totals_use_signed_wide_intermediates request::tests::selected_requires_a_position_reply \
            plan::tests::explicit_integer_input_is_part_of_the_plan tests::round_trip_integer_columns_through_text tests::reject_damaged_integer_handoffs_even_in_skipped_rows \
            tests::compile_against_selected_columns tests::field_check::check_selection_before_opening_input tests::verify_approved_bytes_before_returning_results \
            tests::check_selection_before_filtering tests::selection_digest_checks_combined_rows tests::check_selection_contract \
            tests::batch_receipts_bind_program_array_and_reply \
            tests::separate_inline_reports tests::inline_inputs_have_independent_checks \
            tests::scripts_reuse_only_the_checked_template tests::scripts_check_all_contracts_before_any_scan \
            tests::approve_bound_plans_before_input tests::compare_script_plans_with_independent_bindings \
            scripts::tests::session_releases_slots_between_replies scripts::tests::session_checks_every_binding_and_frame \
            scripts::tests::session_selections_are_complete_and_explicit \
            scripts::tests::session_keeps_standalone_report_bytes \
            tests::preserve_matches_for_each_binding tests::preserve_required_rows_and_duplicate_checks \
            tests::check_ranges_before_selection_and_counting tests::check_range_declarations_and_handoffs \
            tests::complete_intervals_span_parts_before_filters tests::bind_complete_intervals_without_rounding \
            tests::compare_columns_before_selecting_or_grouping tests::check_column_bounds_across_scripts \
            plan::tests::share_comparisons_across_bindings tests::pair_checks_keep_all_observations \
            tests::column_filter_coverage_and_errors tests::comparison_roles_and_exact_bounds \
            tests::validate_final_sums_before_group_filters_and_limits \
            tests::per_group_thresholds_precede_ranking tests::per_group_thresholds_span_parts_and_keep_precision \
            tests::per_group_caps_keep_the_current_winner tests::check_reference_direction_and_sample_sizes \
            tests::fixed_minimum_keeps_the_group_score tests::same_input_counts_reserve_rows_for_both_periods \
            tests::share_uses_all_current_groups tests::share_checks_denominators_before_ranking tests::check_group_share_arguments \
            tests::share_intervals_resolve_after_combining_groups tests::check_both_share_bounds_before_reading \
            tests::per_group_checks_inputs_and_handoffs \
            tests::per_group_ratios_match_exact_baselines tests::per_group_ratio_domains_and_binding \
            tests::report_bound_selects_by_key_before_ranking tests::report_bound_requires_exact_keys_and_measures \
            tests::report_bound_reuses_statistics_and_checks_indicator tests::bind_saved_reference_once_per_argument \
            tests::saved_conditional_counts_keep_zero_and_net_totals tests::saved_hit_counts_must_fit_the_sums_and_row_budget \
            tests::same_metric_checks_only_the_requested_measures tests::same_metric_matches_typed_filters_after_binding \
            tests::reference_items_require_named_measures tests::reference_filters_must_explain_unmatched_rows tests::reference_measures_follow_typed_keys \
            tests::reference_ranges_cover_every_group \
            tests::prior_rows_span_parts_and_preserve_exact_ids tests::prior_rows_compare_means_counts_and_shares \
            tests::prior_count_precedes_cutoff_and_ties tests::prior_count_checks_population_and_budget tests::prior_count_uses_checked_report_counts \
            tests::prior_count_checks_the_prior_predicate \
            tests::require_pairs_compares_exact_ids_and_full_groups tests::require_pairs_checks_every_match_before_cutoff tests::check_pair_contract_before_reading \
            tests::pair_input_before_filtering_either_period tests::preserve_unfiltered_pairs_before_binding \
            tests::prior_rows_check_every_group_before_ranking tests::prior_rows_must_survive_upstream_selection \
            tests::changes_preserve_paired_periods_and_wide_deltas tests::changes_apply_each_cutoff_to_exact_scores tests::changes_require_checked_references_and_two_lists \
            tests::overall_before_change_cutoffs tests::overall_mean_pools_the_same_keys tests::overall_contract_checked_before_reading \
            tests::changes_over_union_account_for_entries_and_exits tests::union_presence_is_independent_of_the_score \
            tests::excess_uses_the_corresponding_group_minimum tests::excess_compares_fractional_gaps_without_rounding \
            tests::rank_budget_headroom_after_refunds tests::headroom_preserves_extremes_and_ties tests::check_headroom_before_reading \
            tests::excess_accepts_past_maxima_and_rejects_invalid_shares \
            tests::absolute_cutoff_precedes_relative_order_and_ties tests::exact_excess_of_shares_and_means tests::validate_excess_in_the_ranked_measure \
            tests::growth_rate_compares_before_ranking_and_pins_the_cutoff tests::growth_rate_preserves_extreme_fractions_and_true_ties \
            tests::growth_rate_validates_all_reference_values \
            tests::complete_rankings_keep_the_last_qualifying_group tests::complete_lists_respect_the_encoded_byte_budget \
            tests::tied_cutoff_is_a_checked_policy tests::include_only_ties_on_the_declared_measures \
            tests::reject_only_ties_crossing_the_approved_limit tests::split_ties_use_final_scores_in_each_ranking \
            tests::group_on_ordered_text_columns tests::validate_every_group_component \
            tests::rank_integer_keys_by_value_across_parts tests::preserve_mixed_keys_through_typed_selection \
            tests::check_numeric_keys_including_skipped_rows \
            tests::require_unique_before_filtering_or_forwarding tests::validate_typed_identity_fields \
            tests::identities_limit_repeated_hits_per_group \
            tests::inventory_of_typed_identities tests::check_inventory_contract \
            tests::maximum_of_observed_values tests::compare_group_maxima_before_cutoff \
            tests::require_groups_before_the_cutoff tests::group_count_range_contracts \
            tests::approved_group_keys_before_cutoff tests::group_inventory_uses_typed_names \
            tests::change_keys_before_both_cutoffs tests::change_keys_follow_exact_scores \
            plan::tests::ranking_lists_have_two_distinct_measures tests::rank_ties_before_truncation tests::separate_rankings_share_checked_groups \
            tests::group_upper_bounds_before_ranking tests::check_upper_bounds_when_binding \
            tests::ascending_rankings_keep_exact_scores_and_key_order \
            tests::shared_capacity_counts_each_selected_key_once \
            tests::check_the_final_list_after_ties_and_merging tests::top_totals_preserve_integer_domains tests::validate_top_ranges_before_reading \
            tests::pooled_mean_uses_original_observations tests::pooled_mean_checks_bounds_and_widths \
            plan::tests::multiline_calls_keep_physical_locations plan::tests::multiline_calls_preserve_statement_boundaries \
            plan::tests::group_filters_follow_the_computed_type tests::filter_final_totals_before_ranking stream::records::tests::validate_even_excluded_totals \
            plan::tests::group_fields_have_distinct_minima tests::require_both_measures_on_the_same_key stream::records::tests::rank_by_one_measure_and_validate_both \
            plan::tests::mean_needs_the_same_rows_for_both_measures tests::compare_group_means_before_cutoff \
            tests::compare_to_a_reference_mean_before_ranking tests::exact_mean_bounds_validate_each_operand \
            tests::strict_bounds_precede_ranking_and_keep_the_reference tests::strict_bounds_validate_literals_and_bindings \
            tests::combine_partials_before_filtering_and_ranking tests::validate_partial_counts_and_columns \
            tests::check_partial_contracts tests::combine_by_original_keys tests::bind_indicator_partials \
            tests::saved_partials_preserve_keys_and_net_amounts tests::saved_partials_check_every_segment \
            tests::saved_partials_cover_exact_source_intervals \
            tests::saved_reports_match_the_bound_producer tests::compare_saved_groups_before_ranking \
            tests::rank_indicator_shares_with_complete_denominators tests::indicator_validation_and_binding \
            stream::records::tests::indicator_checks_misses_and_skipped_rows \
            tests::required_rows_precede_filters_and_span_parts tests::required_fields_are_checked_even_after_a_match \
            plan::tests::row_requirements_share_columns_across_bindings \
            tests::exact_integer_filters_bind_without_treating_text_as_numbers tests::integer_comparisons_preserve_the_scope_of_counts \
            plan::tests::count_if_checks_the_input_field tests::count_charges_without_losing_adjustments stream::records::tests::counting_does_not_filter_rows_or_skip_validation \
            tests::allow_zero_counts_but_reject_impossible_minima \
            stream::records::tests::bounded_ranking_matches_full_sort stream::records::tests::cutoff_changes_discard_only_obsolete_peers \
            tests::conditions_describe_report_matches tests::matched_is_the_validated_report_count tests::a_later_pass_changes_the_decision \
            plan::tests::pipelines plan::tests::duration_filter plan::tests::rejects_unsafe_or_malformed_plans \
            plan::tests::field_locations plan::tests::field_spelling plan::tests::numeric_arguments \
            plan::tests::local_selection stream::select::tests::ordered_output stream::select::tests::check_every_row \
            stream::select::tests::inline_and_wider_selections \
            plan::tests::short_queries plan::tests::combined_filters stream::records::tests::combined_filters \
            stream::records::tests::missing_fields plan::tests::sum_value_is_one_group stream::records::tests::sum_value_before_ranking \
            stream::records::tests::group_keys_stay_local_to_each_row \
            plan::tests::sum_columns_have_types stream::records::tests::sum_by_size stream::records::tests::sum_range_and_ties \
            plan::tests::columns_have_types plan::tests::count_value_is_one_group plan::tests::text_literals stream::records::tests::counts_before_limit \
            stream::records::tests::count_value_before_ranking stream::records::tests::selected_columns_only stream::records::tests::text_matches \
            plan::tests::streaks_need_all_attempts stream::tests::streaks_end_on_pass \
            plan::tests::leaders_consume_one_stream stream::tests::leaders_match_independent_rankings \
            stream::tests::ranks_and_filters stream::tests::bounds \
            stream::tests::longest_run_is_not_the_total stream::tests::peak_ties_and_limits \
            stream::tests::failure_rates stream::tests::close_rates \
            stream::tests::duration_filter_precedes_grouping stream::tests::signature_storage \
            tests::plain_invocations_match_clap protocol::tests::batch_bounds storage::sqlite_job_features \
            tests::script_session_switches_match_clap slots::tests::session_releases_and_rechecks_the_lane \
            program::tests::pinned_program_matches_rust_and_reuses_the_binding \
            program::tests::pin_partial_bindings_match_rust \
            program::tests::reuse_only_the_last_checked_source store::tests::reads_follow_state_changes store::tests::deadline_lookup \
            store::tests::reply_statement_reuse store::tests::confirmation_reuses_the_checked_summary \
            store::tests::replay_does_not_touch_other_jobs store::tests::submission_replay_and_expiry
    )
    fi
    if [ "$parallel" = false ]; then
        check_dependencies
    fi
    # Building the example together with mica also enables development features on the CLI.
    cargo build --locked --release --example control
    cargo build --locked --release --bin mica "$@"
    MICA_BIN="$PWD/target/release/mica"
    MICA_CONTROL="$PWD/target/release/examples/control"
    # On macOS a fresh release path can point to a new file on every
    # build. Prefer Cargo's existing executable only on a byte-for-byte
    # match. Unknown layouts keep the regular release path.
    if [ "$parallel" = true ] && [ "$(uname -s)" = Darwin ] && [ -x "$MICA_BIN" ]; then
        for artifact in "$PWD"/target/release/deps/mica-*; do
            if [ -f "$artifact" ] && [ ! -L "$artifact" ] && [ -x "$artifact" ] &&
               cmp -s "$artifact" "$MICA_BIN"; then
                MICA_BIN="$artifact"
                break
            fi
        done
    fi
    ;;
  prebuilt)
    case "$(uname -s)-$(uname -m)" in
      Darwin-arm64) host=macos-arm64;;
      Linux-x86_64) host=linux-x86_64;;
      *) echo 'No included binary for this host. Run source verification.' >&2; exit 2;;
    esac
    MICA_BIN="$PWD/bin/$host/mica"
    MICA_CONTROL="$PWD/bin/$host/control"
    python3 - "$host" <<'PY'
import hashlib, sys
from pathlib import Path
records = {line.split("  ",1)[1]: line.split("  ",1)[0]
           for line in Path("SHA256SUMS").read_text().splitlines()}
for binary in ["mica","control"]:
    path = Path("bin") / sys.argv[1] / binary
    if hashlib.sha256(path.read_bytes()).hexdigest() != records[str(path)]:
        sys.exit(f"Checksum mismatch for {path}")
PY
    ;;
esac
export MICA_BIN MICA_CONTROL
uname -sm
"$MICA_BIN" --version
"$MICA_BIN" check examples/triage.mica
if [ "$extended" = false ]; then
    # Optional unittest detail for groups that otherwise print only a total.
    run_group() {
        if [ "${MICA_TEST_DURATIONS:-0}" = 1 ]; then
            set -- "$@" --durations 0
        fi
        python3 "$@"
    }
    # Preserve the 24 result groups and their failure boundaries while
    # importing the walkthrough once. --next only separates explicit tests.
    python3 tests/readme.py Walkthrough.test_local_links_and_json Walkthrough.test_quickstart Walkthrough.test_independent_reports Walkthrough.test_batch_submission \
        Walkthrough.test_report_spec_in_guides Walkthrough.test_selected_receipts Walkthrough.test_recorded_benchmark_and_script \
        Walkthrough.test_size_batch Walkthrough.test_adjustment Walkthrough.test_script_tasks Walkthrough.test_recorded_omissions Walkthrough.test_recorded_equality Walkthrough.test_recorded_many Walkthrough.test_recorded_once Walkthrough.test_recorded_columns Walkthrough.test_recorded_streaks Walkthrough.test_reply_steps Walkthrough.test_recorded_reuse Walkthrough.test_recorded_resume \
        Walkthrough.test_recorded_pair Walkthrough.test_recorded_leaders Walkthrough.test_rare_failure Walkthrough.test_replay_and_diagram \
        --next Walkthrough.test_script_contrasts \
        --next Walkthrough.test_check_answer \
        --next Walkthrough.test_answer_limits \
        --next Walkthrough.test_verify_answer Walkthrough.test_attempts \
        --next Walkthrough.test_graded_attempts \
        --next Walkthrough.test_combined_filters \
        --next Walkthrough.test_short_plans \
        --next Walkthrough.test_short_queries \
        --next Walkthrough.test_embedded Walkthrough.test_same_call Walkthrough.test_decision Walkthrough.test_review \
        --next Walkthrough.test_brief \
        --next Walkthrough.test_questions \
        --next Walkthrough.test_missing_fields \
        --next Walkthrough.test_top_files \
        --next Walkthrough.test_top_tools \
        --next Walkthrough.test_top_tests \
        --next Walkthrough.test_named_sum \
        --next Walkthrough.test_handoff \
        --next Walkthrough.test_select_rows \
        --next Walkthrough.test_sum_cost \
        --next Walkthrough.test_filter_cost \
        --next Walkthrough.test_jq_rankings \
        --next Walkthrough.test_jq_tasks Walkthrough.test_varied_answer \
        --next Walkthrough.test_answer_pairs
    run_group tests/storage.py Storage.test_invalid_configuration_is_atomic \
        Storage.test_admin_operations_are_cli_only
    # Three acceptance lists and the real deadline wait have independent homes.
    # Only single-input batches scan on the calling thread. Keep batches
    # with multiple inputs, nested workers and shared Node checks after the join.
    run_group tests/acceptance.py Acceptance.test_sync_and_no_failures Acceptance.test_retained_bytes \
        Acceptance.test_replay_mutation_cancel Acceptance.test_confirm_review_for_text \
        Acceptance.test_selected_mean_after_restart Acceptance.test_combined_rate_one_unit \
        Acceptance.test_selected_budget_after_restart Acceptance.test_selected_impossible_and_empty \
        Acceptance.test_mcp_tools_and_invalid_source Acceptance.test_peak_summary Acceptance.test_failure_rate \
        Acceptance.test_inline_inputs Acceptance.test_script_list_handoff Acceptance.test_same_plan_before_pin Acceptance.test_manifest_ownership \
        Acceptance.test_ranking_session Acceptance.test_group_count_before_wait \
        Acceptance.test_group_keys_before_wait Acceptance.test_change_keys_before_wait \
        Acceptance.test_forward_report_bytes \
        Acceptance.test_manifest_all_or_nothing Acceptance.test_parts_rank_globally Acceptance.test_approved_parts_list \
        Acceptance.test_parts_verified_before_delivery Acceptance.test_run_stdout Acceptance.test_run_requires_local_result \
        Acceptance.test_parts_one_wait_and_replay Acceptance.test_input_sha256 \
        Acceptance.test_wide_integer_handoff \
        --next Acceptance.test_inline_script Acceptance.test_select Acceptance.test_top_only Acceptance.test_forwarded_release_window \
        Acceptance.test_declared_integer_handoff Acceptance.test_pinned_handoff Acceptance.test_expected_parts_request \
        Acceptance.test_preserve_review_inputs Acceptance.test_preserve_bound_handoff Acceptance.test_counted_handoff \
        Acceptance.test_counted_parts_and_wait Acceptance.test_required_ranges Acceptance.test_required_ranges_before_wait \
        Acceptance.test_complete_interval_before_wait Acceptance.test_partial_share_bounds \
        Acceptance.test_window_columns_before_wait Acceptance.test_per_group_budget_handoff \
        Acceptance.test_per_call_budget_handoff Acceptance.test_integer_equality \
        Acceptance.test_column_comparison_after_forwarding Acceptance.test_short_review_receipts \
        Acceptance.test_group_share_handoff Acceptance.test_fixed_and_group_minima Acceptance.test_complete_reference_handoff \
        Acceptance.test_damaged_reference_handoff Acceptance.test_saved_reference_requires_complete_unanswered_report \
        Acceptance.test_prior_rows_handoff Acceptance.test_paired_identity_handoff Acceptance.test_prior_count_handoff \
        Acceptance.test_input_pairs_before_filter_handoff \
        Acceptance.test_program_approval Acceptance.test_check_before_submission \
        Acceptance.test_pinned_report Acceptance.test_bound_replay \
        --next Acceptance.test_changes_handoff Acceptance.test_overall_change_handoff Acceptance.test_excess_rank_before_wait \
        Acceptance.test_union_change_handoff \
        Acceptance.test_growth_rate_handoff Acceptance.test_excess_cutoff_handoff Acceptance.test_integer_group_handoff \
        Acceptance.test_check_selection_handoff Acceptance.test_selection_digest_handoff Acceptance.test_group_upper_handoff \
        Acceptance.test_upper_share_handoff Acceptance.test_headroom_delivery Acceptance.test_separate_rankings \
        Acceptance.test_mean_handoff Acceptance.test_mean_before_truncation Acceptance.test_reference_mean_handoff \
        Acceptance.test_indicator_handoff Acceptance.test_strict_group_handoff Acceptance.test_partial_totals_handoff \
        Acceptance.test_partial_plan_handoff Acceptance.test_bound_rules Acceptance.test_argument_diagnostics \
        Acceptance.test_sum_resume Acceptance.test_named_sum_resume Acceptance.test_text_selection \
        Acceptance.test_record_columns Acceptance.test_failure_streaks Acceptance.test_count_and_duration \
        Acceptance.test_duration_filter Acceptance.test_combined_filters Acceptance.test_short_queries \
        Acceptance.test_multiline_calls \
        Acceptance.test_junit_import Acceptance.test_top_ranges_before_wait \
        Acceptance.test_wide_integer_pages \
        --next Scheduling.test_deadline_persistence_replay_and_conflict \
        Scheduling.test_expired_replies_are_not_accepted \
        --next Acceptance.test_reviewed_decision_handoff Acceptance.test_reviewed_resume_offset \
        Acceptance.test_positions_review_after_restart Acceptance.test_positions_use_the_actual_array \
        Acceptance.test_confirm_review_after_restart Acceptance.test_review_by_keys_after_restart \
        Acceptance.test_review_by_mixed_keys Acceptance.test_selected_mean_from_partials \
        Acceptance.test_selected_share_from_partials \
        Acceptance.test_batch_receipts Acceptance.test_forwarded_integers \
        Acceptance.test_declared_integer_delivery Acceptance.test_group_minimum \
        Acceptance.test_expected_requests \
        Acceptance.test_per_group_reference_handoff Acceptance.test_bind_approved_reference_job \
        Acceptance.test_approve_arguments_before_script_choice Acceptance.test_same_metric_handoff \
        Acceptance.test_peak_handoff \
        Acceptance.test_exact_build_after_forwarding Acceptance.test_every_qualifying_group \
        Acceptance.test_composite_groups Acceptance.test_unique_input \
        Acceptance.test_required_rows Acceptance.test_selection_digest_before_wait Acceptance.test_joint_review \
        Acceptance.test_ranking_priority Acceptance.test_ascending_handoff Acceptance.test_group_upper_partials \
        Acceptance.test_reference_caps_before_ranking Acceptance.test_cutoff_ties \
        Acceptance.test_reject_split_ties Acceptance.test_merged_handoff Acceptance.test_partial_node_reader \
        Acceptance.test_composite_partial_handoff Acceptance.test_original_keys_after_merge \
        Acceptance.test_pin_partial_producer Acceptance.test_covered_partial_handoff Acceptance.test_saved_partial_decision \
        Acceptance.test_joint_partial_approval Acceptance.test_checked_partial_rule Acceptance.test_partial_reference_decision \
        Acceptance.test_scoped_count Acceptance.test_named_count \
        Acceptance.test_batch_shares_scans_not_decisions Acceptance.test_mcp_tool_contract Acceptance.test_mcp_batch \
        Acceptance.test_analysis_per_pass Acceptance.test_selected_receipts Acceptance.test_pending_detail_cursor \
        Acceptance.test_pending_detail_bytes
    python3 examples/peak_batch.py
    echo 'Daily checks passed. Extended trials and benchmarks were not run.'
    exit 0
fi
python3 tests/readme.py
if [ -f tests/pilot_metrics.py ]; then python3 tests/pilot_metrics.py; fi
python3 tests/scheduling.py
python3 tests/storage.py
measure storage_trial storage
python3 tests/acceptance.py
measure contention contention
measure benchmark benchmark
if [ -n "$out" ]; then
    (set -C; python3 scripts/summarize.py "$out" "$MICA_BIN" > "$out/summary.json")
    cat "$out/summary.json"
fi
