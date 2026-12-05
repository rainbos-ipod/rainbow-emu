//! A 16-bit stereo PCM WAV writer for what the I2S output played.

/// A WAV of `frames`, each a FIFO word in the 16-bit packed format 3.1.1 sets
/// (FIFO format 7 in the I2S control register): the left sample in the low
/// half and the right in the high half, as in Rockbox's PP502x driver.
pub fn encode(frames: &[u32], rate: u32) -> Vec<u8> {
    let data_len = (frames.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes()); // channels
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes()); // bytes a second
    b.extend_from_slice(&4u16.to_le_bytes()); // bytes a frame
    b.extend_from_slice(&16u16.to_le_bytes()); // bits a sample
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for f in frames {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b
}
