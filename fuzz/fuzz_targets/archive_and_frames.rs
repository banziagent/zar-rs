#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use zarlib::{
    BlockFrame, CommitHeader, CommitValidationLimits, ContainerHeader, HeaderFrame,
    operations::{
        ArchiveListingLimits, CommitSelection, FilterSet, PasswordSet,
        extract_archive_reader_to_memory_with_limits, list_archive_reader_with_selection_and_limits,
    },
};

const MAX_INPUT_SIZE: usize = 4 * 1024 * 1024;
const MAX_FRAME_SIZE: usize = 256 * 1024;
const MAX_UNCOMPRESSED_SIZE: usize = 256 * 1024;
const MAX_TOTAL_HEADER_SIZE: u64 = 512 * 1024;
const MAX_TOTAL_EXTRACT_SIZE: u64 = 512 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_INPUT_SIZE {
        return;
    }

    let mut input = Cursor::new(data);
    let _ = ContainerHeader::read_from(&mut input);

    let mut input = Cursor::new(data);
    let _ = CommitHeader::read_fixed(&mut input);

    let mut input = Cursor::new(data);
    if let Ok(frame) = HeaderFrame::read_from(&mut input, MAX_FRAME_SIZE) {
        let _ = frame.uncompressed(MAX_UNCOMPRESSED_SIZE);
    }

    let mut input = Cursor::new(data);
    if let Ok(frame) = BlockFrame::read_from(&mut input, MAX_FRAME_SIZE) {
        let _ = frame.uncompressed_at_most(MAX_UNCOMPRESSED_SIZE);
    }

    let limits = ArchiveListingLimits {
        validation: CommitValidationLimits {
            max_frame_payload_size: MAX_FRAME_SIZE,
            max_uncompressed_block_size: MAX_UNCOMPRESSED_SIZE,
            max_blocks: 256,
            max_logical_header_size: MAX_TOTAL_HEADER_SIZE as usize,
        },
        max_commits: 64,
        max_total_header_size: MAX_TOTAL_HEADER_SIZE,
    };
    let selection = CommitSelection::default();
    let passwords = PasswordSet::default();
    let filters = FilterSet::default();

    let mut input = Cursor::new(data);
    let _ = list_archive_reader_with_selection_and_limits(
        &mut input,
        selection,
        &passwords,
        limits,
    );

    let mut input = Cursor::new(data);
    let _ = extract_archive_reader_to_memory_with_limits(
        &mut input,
        selection,
        &passwords,
        &filters,
        limits,
        MAX_TOTAL_EXTRACT_SIZE,
    );
});