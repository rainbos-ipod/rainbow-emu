//! WAV writers for what the I2S output played: as 16-bit PCM, and as the
//! headphones got it, scaled by the codec's gain, as 32-bit float.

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

/// A 32-bit float stereo WAV of what the headphones got: each sample of
/// `frames`, as a fraction of full scale, times the amplitude of the headphone
/// gain it played at, from `gains` (left register in the low half, right in
/// the high half, as `headphone::Headphone::headphone` gives them). Full scale at
/// 0 dB is 1.0; at the WM8975's top, +6 dB, it is 2.0.
pub fn encode_headphone(frames: &[u32], gains: &[u32], rate: u32) -> Vec<u8> {
    use crate::devices::headphone::amplitude;
    assert_eq!(frames.len(), gains.len());
    let data_len = (frames.len() * 8) as u32;
    let mut b = Vec::with_capacity(58 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(50 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&18u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    b.extend_from_slice(&2u16.to_le_bytes()); // channels
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 8).to_le_bytes()); // bytes a second
    b.extend_from_slice(&8u16.to_le_bytes()); // bytes a frame
    b.extend_from_slice(&32u16.to_le_bytes()); // bits a sample
    b.extend_from_slice(&0u16.to_le_bytes()); // no extension
    b.extend_from_slice(b"fact");
    b.extend_from_slice(&4u32.to_le_bytes());
    b.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for (f, g) in frames.iter().zip(gains) {
        let left = *f as u16 as i16 as f32 / 32768.0 * amplitude(*g as u16);
        let right = (*f >> 16) as u16 as i16 as f32 / 32768.0 * amplitude((*g >> 16) as u16);
        b.extend_from_slice(&left.to_le_bytes());
        b.extend_from_slice(&right.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headphone_wav_scales_each_channel_by_the_gain_it_played_at() {
        // Full scale left, half scale negative right; at 0 dB, then -6 dB left and mute right, then +6 dB both.
        let frame = 0x7fffu32 | (0xc000u32 << 16);
        let gains = [0x0079_0079, 0x0000_0073, 0x007f_007f];
        let wav = encode_headphone(&[frame; 3], &gains, 44_100);
        let u16_at = |at: usize| u16::from_le_bytes(wav[at..at + 2].try_into().unwrap());
        let u32_at = |at: usize| u32::from_le_bytes(wav[at..at + 4].try_into().unwrap());
        assert_eq!((&wav[0..4], &wav[8..16], &wav[38..42], &wav[50..54]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"fact"[..], &b"data"[..]));
        assert_eq!(u32_at(4) as usize, wav.len() - 8);
        // Float, two channels, 44,100 frames a second, eight bytes a frame, 32 bits; three frames.
        assert_eq!((u16_at(20), u16_at(22), u32_at(24), u32_at(28), u16_at(32), u16_at(34)), (3, 2, 44_100, 352_800, 8, 32));
        assert_eq!((u32_at(46), u32_at(54)), (3, 24));
        let s: Vec<f32> = wav[58..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let full = 32767.0 / 32768.0;
        let six = 10f32.powf(6.0 / 20.0);
        assert_eq!(s[..2], [full, -0.5]);
        assert!((s[2] - full / six).abs() < 1e-6 && s[3] == 0.0);
        assert!((s[4] - full * six).abs() < 1e-6 && (s[5] + 0.5 * six).abs() < 1e-6);
    }
}
