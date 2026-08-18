// shared-core - bitdrift's common client/server libraries
// Copyright Bitdrift, Inc. All rights reserved.
//
// Use of this source code is governed by a source available license that can be found in the
// LICENSE.polyform file or at:
// https://polyformproject.org/wp-content/uploads/2020/06/PolyForm-Shield-1.0.0.txt

//! Turns a Dart stack trace into an issue report.
//!
//! Flutter apps reach this through the Capture Flutter plugin. A Dart exception never kills the
//! process, so it cannot arrive through a crash handler the way a JVM or native crash does — the
//! runtime hands over the trace as text instead, exactly like React Native does for JavaScript.
//!
//! Dart writes frames as `#3      Class.method (package:app/file.dart:12:3)`, with the location in
//! parentheses and an ordinal that is redundant with the frame order. Lines that are not frames,
//! `<asynchronous suspension>` in particular, mark a gap between scheduling and execution rather
//! than a place in the code, and are dropped.

#[cfg(test)]
#[path = "./dart_tests.rs"]
mod dart_tests;

use bd_proto::flatbuffers::report::bitdrift_public::fbs::issue_reporting::v_1;
use flatbuffers::FlatBufferBuilder;
use nom::bytes::complete::{tag, take_till, take_while1};
use nom::character::complete::{char, digit1, space1};
use nom::combinator::map;
use nom::sequence::{delimited, pair, preceded};
use nom::{IResult, Parser};

#[derive(Debug, PartialEq, Eq)]
pub struct DartFrame {
  pub function_name: String,
  pub file_path: String,
  pub line: i64,
  pub column: i64,
  /// Frames from the application's own packages, as opposed to the Dart SDK and the framework.
  pub in_app: bool,
}

pub struct DartDeviceMetrics {
  pub platform: v_1::Platform,
  pub manufacturer: Option<String>,
  pub model: Option<String>,
  pub os_version: Option<String>,
  pub os_brand: Option<String>,
}

pub struct DartAppMetrics {
  pub app_id: Option<String>,
  pub version: Option<String>,
  pub version_code: Option<i64>,
}

/// Parses every frame a Dart trace describes, in the order the runtime wrote them.
pub fn parse_dart_stack_trace(stack_trace: &str) -> impl Iterator<Item = DartFrame> + '_ {
  stack_trace.lines().filter_map(parse_dart_frame)
}

fn parse_dart_frame(line: &str) -> Option<DartFrame> {
  let (_, (function_name, location)) = parse_frame_with_nom(line.trim()).ok()?;
  let (file_path, line_number, column) = parse_location(location);

  Some(DartFrame {
    function_name: function_name.to_string(),
    in_app: is_application_frame(&file_path),
    file_path,
    line: line_number,
    column,
  })
}

fn parse_frame_with_nom(input: &str) -> IResult<&str, (&str, &str)> {
  preceded(
    (char('#'), digit1, space1),
    map(
      pair(
        take_till(|c| c == '('),
        delimited(tag("("), take_while1(|c| c != ')'), tag(")")),
      ),
      |(function_name, location): (&str, &str)| (function_name.trim(), location.trim()),
    ),
  )
  .parse(input)
}

/// Splits `package:app/file.dart:12:3` into its parts.
///
/// Only the last two colons separate the position; the ones before them belong to the URI scheme,
/// so a `package:` or `dart:` path survives intact.
fn parse_location(location: &str) -> (String, i64, i64) {
  let Some(last_colon) = location.rfind(':') else {
    return (location.to_string(), 0, 0);
  };
  let Some(second_last_colon) = location[.. last_colon].rfind(':') else {
    return (location.to_string(), 0, 0);
  };

  let line = location[second_last_colon + 1 .. last_colon].parse().ok();
  let column = location[last_colon + 1 ..].parse().ok();

  match (line, column) {
    (Some(line), Some(column)) => (location[.. second_last_colon].to_string(), line, column),
    // A path that happens to carry colons but no position, such as `dart:async`.
    _ => (location.to_string(), 0, 0),
  }
}

/// Everything the Dart SDK and the Flutter framework own is out of app; the rest is the app's.
fn is_application_frame(file_path: &str) -> bool {
  !file_path.starts_with("dart:") && !file_path.starts_with("package:flutter/")
}

fn build_dart_error_report(
  error_name: &str,
  error_message: &str,
  stack_trace: &str,
  is_fatal: bool,
  timestamp_seconds: u64,
  timestamp_nanos: u32,
  device_metrics: &DartDeviceMetrics,
  app_metrics: &DartAppMetrics,
  sdk_id: &str,
  sdk_version: &str,
) -> Vec<u8> {
  let mut builder = FlatBufferBuilder::new();
  let timestamp = v_1::Timestamp::new(timestamp_seconds, timestamp_nanos);

  let error_name_offset = builder.create_string(error_name);
  let error_message_offset = builder.create_string(error_message);

  let frame_offsets: Vec<_> = parse_dart_stack_trace(stack_trace)
    .map(|frame| {
      let function_name_offset = builder.create_string(&frame.function_name);
      let file_path_offset = builder.create_string(&frame.file_path);
      let source_file = v_1::SourceFile::create(
        &mut builder,
        &v_1::SourceFileArgs {
          path: Some(file_path_offset),
          line: frame.line,
          column: frame.column,
          abs_path: None,
        },
      );

      v_1::Frame::create(
        &mut builder,
        &v_1::FrameArgs {
          type_: v_1::FrameType::Dart,
          symbol_name: Some(function_name_offset),
          symbolicated_name: Some(function_name_offset),
          source_file: Some(source_file),
          in_app: frame.in_app,
          // Dart traces carry names and positions already; nothing is left to symbolicate unless
          // the app was built obfuscated, which the backend decides on its own.
          frame_status: v_1::FrameStatus::Symbolicated,
          ..Default::default()
        },
      )
    })
    .collect();

  let frames_vector = builder.create_vector(&frame_offsets);
  let error = v_1::Error::create(
    &mut builder,
    &v_1::ErrorArgs {
      name: Some(error_name_offset),
      reason: Some(error_message_offset),
      stack_trace: Some(frames_vector),
      ..Default::default()
    },
  );

  let report_type = if is_fatal {
    v_1::ReportType::DartFatalError
  } else {
    v_1::ReportType::DartNonFatalError
  };

  let manufacturer_offset = device_metrics
    .manufacturer
    .as_ref()
    .map(|m| builder.create_string(m));
  let model_offset = device_metrics
    .model
    .as_ref()
    .map(|m| builder.create_string(m));

  let mut device_info = v_1::DeviceMetricsArgs {
    platform: device_metrics.platform,
    manufacturer: manufacturer_offset,
    model: model_offset,
    time: Some(&timestamp),
    ..Default::default()
  };

  if device_metrics.os_version.is_some() || device_metrics.os_brand.is_some() {
    let os_version_offset = device_metrics
      .os_version
      .as_ref()
      .map(|v| builder.create_string(v));
    let os_brand_offset = device_metrics
      .os_brand
      .as_ref()
      .map(|b| builder.create_string(b));
    let os_build = v_1::OSBuild::create(
      &mut builder,
      &v_1::OSBuildArgs {
        version: os_version_offset,
        brand: os_brand_offset,
        ..Default::default()
      },
    );
    device_info.os_build = Some(os_build);
  }

  let mut app_info = v_1::AppMetricsArgs {
    app_id: app_metrics
      .app_id
      .as_ref()
      .map(|id| builder.create_string(id)),
    version: app_metrics
      .version
      .as_ref()
      .map(|v| builder.create_string(v)),
    ..Default::default()
  };

  if let Some(version_code) = app_metrics.version_code {
    let build_number = v_1::AppBuildNumber::create(
      &mut builder,
      &v_1::AppBuildNumberArgs {
        version_code,
        ..Default::default()
      },
    );
    app_info.build_number = Some(build_number);
  }

  let sdk_id_offset = builder.create_string(sdk_id);
  let sdk_version_offset = builder.create_string(sdk_version);
  let sdk_info = v_1::SDKInfo::create(
    &mut builder,
    &v_1::SDKInfoArgs {
      id: Some(sdk_id_offset),
      version: Some(sdk_version_offset),
    },
  );

  let thread_details = v_1::ThreadDetails::create(
    &mut builder,
    &v_1::ThreadDetailsArgs {
      count: 0,
      threads: None,
    },
  );

  let args = v_1::ReportArgs {
    sdk: Some(sdk_info),
    type_: report_type,
    errors: Some(builder.create_vector(&[error])),
    app_metrics: Some(v_1::AppMetrics::create(&mut builder, &app_info)),
    device_metrics: Some(v_1::DeviceMetrics::create(&mut builder, &device_info)),
    thread_details: Some(thread_details),
    ..Default::default()
  };
  let report_offset = v_1::Report::create(&mut builder, &args);

  builder.finish(report_offset, None);
  builder.finished_data().to_vec()
}

#[allow(clippy::too_many_arguments)]
pub fn build_dart_error_report_to_file(
  error_name: &str,
  error_message: &str,
  stack_trace: &str,
  is_fatal: bool,
  timestamp_seconds: u64,
  timestamp_nanos: u32,
  device_metrics: &DartDeviceMetrics,
  app_metrics: &DartAppMetrics,
  sdk_id: &str,
  sdk_version: &str,
  destination_path: &str,
) -> anyhow::Result<()> {
  let bytes = build_dart_error_report(
    error_name,
    error_message,
    stack_trace,
    is_fatal,
    timestamp_seconds,
    timestamp_nanos,
    device_metrics,
    app_metrics,
    sdk_id,
    sdk_version,
  );
  std::fs::write(destination_path, bytes)
    .map_err(|e| anyhow::anyhow!("failed to write report to file: {e}"))?;

  Ok(())
}
