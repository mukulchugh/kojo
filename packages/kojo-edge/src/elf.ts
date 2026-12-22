/**
 * Just enough ELF reading to check the kojo binary before it is bundled into a Vercel function:
 * it must be a 64-bit little-endian x86_64 executable, and a static one (no PT_INTERP program
 * header) so it does not depend on the glibc of the function's Amazon Linux 2023 image.
 */
export interface ElfInfo {
  elf: boolean;
  x86_64: boolean;
  /** True when no program header asks for a dynamic loader (PT_INTERP). */
  staticLinked: boolean;
}

const PT_INTERP = 3;

export function inspectElf(buf: Uint8Array): ElfInfo {
  const no: ElfInfo = { elf: false, x86_64: false, staticLinked: false };
  if (buf.length < 64 || buf[0] !== 0x7f || buf[1] !== 0x45 || buf[2] !== 0x4c || buf[3] !== 0x46) return no;
  // EI_CLASS 2 is 64-bit, EI_DATA 1 is little-endian. Anything else is not a binary Vercel can run.
  if (buf[4] !== 2 || buf[5] !== 1) return { ...no, elf: true };
  const v = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  const machine = v.getUint16(0x12, true);
  const phoff = Number(v.getBigUint64(0x20, true));
  const phentsize = v.getUint16(0x36, true);
  const phnum = v.getUint16(0x38, true);
  let interp = false;
  for (let i = 0; i < phnum; i++) {
    const at = phoff + i * phentsize;
    if (at + 4 > buf.length) return { elf: true, x86_64: machine === 0x3e, staticLinked: false };
    if (v.getUint32(at, true) === PT_INTERP) interp = true;
  }
  return { elf: true, x86_64: machine === 0x3e, staticLinked: !interp };
}
