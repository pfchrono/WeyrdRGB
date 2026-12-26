//! Temperatures and fan speeds for the window: graphics cards from Windows itself (what Task Manager shows),
//! the motherboard and the processor from the light service. Read only while the window asks.

use serde::Serialize;
use windows::{
    Wdk::Graphics::Direct3D::{
        D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERREGISTRYINFO, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter, D3DKMTEnumAdapters2,
        D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERREGISTRYINFO, KMTQUERYADAPTERINFOTYPE,
    },
};

use crate::rgb::{self, service::board::Sensors};

#[derive(Debug, Serialize)]
pub struct Card {
    name: String,
    temp: Option<f32>,
    rpm: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct All {
    cards: Vec<Card>,
    /// None — the light service does not run
    board: Option<Sensors>,
}

fn ask<T: Default>(adapter: u32, what: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
    let mut v = T::default();
    let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: adapter, Type: what, pPrivateDriverData: (&raw mut v).cast(), PrivateDriverDataSize: size_of::<T>() as u32 };
    unsafe { D3DKMTQueryAdapterInfo(&mut q) }.is_ok().then_some(v)
}

/// Tenths of a degree, as the driver gives them; 0 — it does not say.
fn card(name: String, p: &D3DKMT_ADAPTER_PERFDATA) -> Option<Card> {
    let temp = (1..=1500).contains(&p.Temperature).then_some(p.Temperature as f32 / 10.0);
    temp.map(|t| Card { name, temp: Some(t), rpm: (p.FanRPM < 20_000).then_some(p.FanRPM) })
}

fn cards() -> Vec<Card> {
    let mut list = [D3DKMT_ADAPTERINFO::default(); 16];
    let mut e = D3DKMT_ENUMADAPTERS2 { NumAdapters: list.len() as u32, pAdapters: list.as_mut_ptr() };
    if unsafe { D3DKMTEnumAdapters2(&mut e) }.is_err() {
        return Vec::new();
    }
    let mut out: Vec<Card> = Vec::new();
    for a in &list[..list.len().min(e.NumAdapters as usize)] {
        if let Some(c) = ask::<D3DKMT_ADAPTER_PERFDATA>(a.hAdapter, KMTQAITYPE_ADAPTERPERFDATA).and_then(|p| {
            let n = ask::<D3DKMT_ADAPTERREGISTRYINFO>(a.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO).map(|r| r.AdapterString);
            let n = n.map(|n| String::from_utf16_lossy(n.split(|c| *c == 0).next().unwrap_or(&[]))).unwrap_or_default();
            card(if n.is_empty() { "Graphics card".into() } else { n }, &p)
        }) {
            out.push(c);
        }
        let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter }) };
    }
    out
}

pub fn read() -> All {
    All { cards: cards(), board: rgb::board_sensors() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card() {
        let c = card("X".into(), &D3DKMT_ADAPTER_PERFDATA { Temperature: 455, FanRPM: 0, ..Default::default() }).unwrap();
        assert_eq!((c.temp, c.rpm), (Some(45.5), Some(0)));
        assert!(card("Basic".into(), &D3DKMT_ADAPTER_PERFDATA::default()).is_none());
    }

    /// This PC: `cargo test real_sensors -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_sensors() {
        println!("{:#?}", read());
    }
}
