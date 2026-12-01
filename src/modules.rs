//! 菜单栏和桌面窗口可以选择显示的模块（固定顺序），用位集合存进设置（D-043）。

use crate::i18n::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Module {
    Cpu,
    Mem,
    Temp,
    Gpu,
    Net,
    Bat,
    Power,
    Disk,
}

impl Module {
    /// 菜单栏和桌面窗口里的固定顺序。
    pub const ALL: [Module; 8] = [
        Module::Cpu,
        Module::Mem,
        Module::Temp,
        Module::Gpu,
        Module::Net,
        Module::Bat,
        Module::Power,
        Module::Disk,
    ];

    pub fn bit(self) -> u16 {
        1 << (self as u16)
    }

    /// 等宽大写短标签（菜单栏和“仪器”标注用，不翻译，和面板表头一致）。
    pub fn tag(self) -> &'static str {
        match self {
            Module::Cpu => "CPU",
            Module::Mem => "MEM",
            Module::Temp => "TEMP",
            Module::Gpu => "GPU",
            Module::Net => "NET",
            Module::Bat => "BAT",
            Module::Power => "PWR",
            Module::Disk => "DISK",
        }
    }

    /// “极简”菜单栏样式的单字前缀。
    pub fn letter(self) -> &'static str {
        match self {
            Module::Cpu => "C",
            Module::Mem => "M",
            Module::Temp => "T",
            Module::Gpu => "G",
            Module::Net => "N",
            Module::Bat => "B",
            Module::Power => "P",
            Module::Disk => "D",
        }
    }

    /// 设置菜单里的名字。
    pub fn key(self) -> Key {
        match self {
            Module::Cpu => Key::ModCpu,
            Module::Mem => Key::ModMem,
            Module::Temp => Key::ModTemp,
            Module::Gpu => Key::ModGpu,
            Module::Net => Key::ModNet,
            Module::Bat => Key::ModBat,
            Module::Power => Key::ModPower,
            Module::Disk => Key::ModDisk,
        }
    }

    pub fn from_index(i: usize) -> Option<Module> {
        Module::ALL.get(i).copied()
    }
}

/// 模块集合（位集合，按 `Module::ALL` 的顺序迭代）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Mods(pub u16);

impl Mods {
    pub const NONE: Mods = Mods(0);
    const MASK: u16 = (1 << Module::ALL.len()) - 1;

    pub fn of(ms: &[Module]) -> Mods {
        Mods(ms.iter().fold(0, |a, m| a | m.bit()))
    }
    /// 菜单栏默认：CPU、温度（和以前一样）。
    pub fn menu_default() -> Mods {
        Mods::of(&[Module::Cpu, Module::Temp])
    }
    /// 桌面窗口默认：和以前的“卡片”一样（CPU + 内存、温度、下载、电池）。
    pub fn desk_default() -> Mods {
        Mods::of(&[
            Module::Cpu,
            Module::Mem,
            Module::Temp,
            Module::Net,
            Module::Bat,
        ])
    }
    pub fn sanitized(self) -> Mods {
        Mods(self.0 & Self::MASK)
    }
    pub fn has(self, m: Module) -> bool {
        self.0 & m.bit() != 0
    }
    pub fn toggled(self, m: Module) -> Mods {
        Mods(self.0 ^ m.bit())
    }
    pub fn is_empty(self) -> bool {
        self.0 & Self::MASK == 0
    }
    pub fn len(self) -> usize {
        (self.0 & Self::MASK).count_ones() as usize
    }
    pub fn iter(self) -> impl Iterator<Item = Module> {
        Module::ALL.into_iter().filter(move |m| self.has(*m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_bits() {
        let m = Mods::of(&[Module::Disk, Module::Cpu, Module::Net]);
        assert_eq!(
            m.iter().collect::<Vec<_>>(),
            vec![Module::Cpu, Module::Net, Module::Disk],
            "按固定顺序"
        );
        assert_eq!(m.len(), 3);
        assert!(!m.toggled(Module::Cpu).has(Module::Cpu));
        assert_eq!(Mods(0xFFFF).sanitized().len(), 8);
        assert!(Mods::NONE.is_empty());
        assert_eq!(Module::from_index(7), Some(Module::Disk));
    }
}
