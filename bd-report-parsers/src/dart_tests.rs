// shared-core - bitdrift's common client/server libraries
// Copyright Bitdrift, Inc. All rights reserved.
//
// Use of this source code is governed by a source available license that can be found in the
// LICENSE.polyform file or at:
// https://polyformproject.org/wp-content/uploads/2020/06/PolyForm-Shield-1.0.0.txt

use super::*;
use itertools::Itertools;

const STACK: &str = "#0      DebugView.build.<anonymous closure> \
                     (package:mf_pos/debug/debug_view.dart:179:104)\n#1      \
                     _InkResponseState.handleTap (package:flutter/src/material/ink_well.dart:1170:21)\n#2      \
                     _rootRunUnary (dart:async/zone.dart:1407:13)";

#[test]
fn parses_a_flutter_stack() {
  let frames = parse_dart_stack_trace(STACK).collect_vec();

  assert_eq!(frames.len(), 3);
  assert_eq!(frames[0].function_name, "DebugView.build.<anonymous closure>");
  assert_eq!(frames[0].file_path, "package:mf_pos/debug/debug_view.dart");
  assert_eq!(frames[0].line, 179);
  assert_eq!(frames[0].column, 104);
}

#[test]
fn keeps_the_uri_scheme_out_of_the_position() {
  let frames = parse_dart_stack_trace("#0      main (package:app/main.dart:12:3)").collect_vec();

  assert_eq!(frames[0].file_path, "package:app/main.dart");
  assert_eq!(frames[0].line, 12);
  assert_eq!(frames[0].column, 3);
}

#[test]
fn tells_application_frames_from_the_sdk_and_the_framework() {
  let frames = parse_dart_stack_trace(STACK).collect_vec();

  assert!(frames[0].in_app, "the app's own package is in app");
  assert!(!frames[1].in_app, "the Flutter framework is not");
  assert!(!frames[2].in_app, "the Dart SDK is not");
}

#[test]
fn drops_lines_that_do_not_describe_a_frame() {
  let stack = "#0      first (package:app/a.dart:1:1)\n<asynchronous suspension>\n#1      second \
               (package:app/b.dart:2:2)";

  let frames = parse_dart_stack_trace(stack).collect_vec();

  assert_eq!(frames.len(), 2);
  assert_eq!(frames[1].function_name, "second");
}

#[test]
fn survives_a_location_without_a_position() {
  let frames = parse_dart_stack_trace("#0      run (dart:async)").collect_vec();

  assert_eq!(frames[0].file_path, "dart:async");
  assert_eq!(frames[0].line, 0);
  assert_eq!(frames[0].column, 0);
}

#[test]
fn builds_a_report_typed_as_dart() {
  let bytes = build_dart_error_report(
    "StateError",
    "cart is empty",
    STACK,
    true,
    1_755_000_000,
    0,
    &DartDeviceMetrics {
      platform: v_1::Platform::Android,
      manufacturer: Some("samsung".to_string()),
      model: Some("SM-A236B".to_string()),
      os_version: Some("14".to_string()),
      os_brand: Some("Android".to_string()),
    },
    &DartAppMetrics {
      app_id: Some("io.most.mostpos".to_string()),
      version: Some("4.0.0".to_string()),
      version_code: Some(200),
    },
    "io.bitdrift.capture_flutter",
    "0.22.16",
  );

  let report = v_1::root_as_report(&bytes).expect("the report is a valid flatbuffer");

  assert_eq!(report.type_(), v_1::ReportType::DartFatalError);

  let errors = report.errors().expect("the report carries the error");
  assert_eq!(errors.get(0).name(), Some("StateError"));
  assert_eq!(errors.get(0).reason(), Some("cart is empty"));

  let frames = errors.get(0).stack_trace().expect("frames survived");
  assert_eq!(frames.len(), 3);
  assert_eq!(frames.get(0).type_(), v_1::FrameType::Dart);
  assert_eq!(
    frames.get(0).source_file().and_then(|file| file.path()),
    Some("package:mf_pos/debug/debug_view.dart")
  );
  assert_eq!(frames.get(0).source_file().map(|file| file.line()), Some(179));
}

#[test]
fn marks_a_survivable_error_as_non_fatal() {
  let bytes = build_dart_error_report(
    "StateError",
    "cart is empty",
    STACK,
    false,
    1_755_000_000,
    0,
    &DartDeviceMetrics {
      platform: v_1::Platform::Android,
      manufacturer: None,
      model: None,
      os_version: None,
      os_brand: None,
    },
    &DartAppMetrics {
      app_id: None,
      version: None,
      version_code: None,
    },
    "io.bitdrift.capture_flutter",
    "0.22.16",
  );

  let report = v_1::root_as_report(&bytes).expect("the report is a valid flatbuffer");

  assert_eq!(report.type_(), v_1::ReportType::DartNonFatalError);
}
