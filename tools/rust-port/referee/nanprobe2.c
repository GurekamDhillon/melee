// Gekko NaN probe, part 2 (notes/nan.md): the ops a sim NaN can come from that nanprobe.c does not cover (frsqrte and
// fres specials, fdivs, double-precision invalid ops, fsel, fnabs, fctiwz's low word, the PSVECNormalize sequence on a
// zero vector, paired-single invalid ops). Results printed as bits: single rows as the f32 word, double rows as the high
// word of the double, fctiwz rows as the low word.
typedef unsigned int u32; typedef unsigned long long u64;
__attribute__((noinline, used)) void OSReport(const char *fmt, ...) { __asm__ volatile("" : : "r"(fmt) : "memory"); }
static float F(u32 b) { union { u32 u; float f; } c = { b }; return c.f; }
static u32 B(float f) { union { float f; u32 u; } c = { f }; return c.u; }
static double D(u64 b) { union { u64 u; double f; } c = { b }; return c.f; }
static u32 H(double d) { union { double f; u64 u; } c = { d }; return (u32)(c.u >> 32); }
static u32 L(double d) { union { double f; u64 u; } c = { d }; return (u32)c.u; }
#define OP1D(name, ins) static double name(double a) { double r; __asm__ volatile(ins " %0,%1" : "=f"(r) : "f"(a)); return r; }
#define OP2S(name, ins) static float name(float a, float b) { float r; __asm__ volatile(ins " %0,%1,%2" : "=f"(r) : "f"(a), "f"(b)); return r; }
#define OP2D(name, ins) static double name(double a, double b) { double r; __asm__ volatile(ins " %0,%1,%2" : "=f"(r) : "f"(a), "f"(b)); return r; }
OP1D(frsqrte_, "frsqrte") OP1D(fres_, "fres") OP1D(fnabs_, "fnabs") OP1D(fctiwz_, "fctiwz") OP1D(frsp_, "frsp") OP1D(fneg_, "fneg")
OP2S(fdivs_, "fdivs") OP2S(fsubs_, "fsubs") OP2S(fmuls_, "fmuls")
OP2D(fsub_, "fsub") OP2D(fmul_, "fmul") OP2D(fdiv_, "fdiv")
static double fmadd_(double a, double c, double b) { double r; __asm__ volatile("fmadd %0,%1,%2,%3" : "=f"(r) : "f"(a), "f"(c), "f"(b)); return r; }
static float fnmsubs_(float a, float c, float b) { float r; __asm__ volatile("fnmsubs %0,%1,%2,%3" : "=f"(r) : "f"(a), "f"(c), "f"(b)); return r; }
static double fsel_(double a, double c, double b) { double r; __asm__ volatile("fsel %0,%1,%2,%3" : "=f"(r) : "f"(a), "f"(c), "f"(b)); return r; }
// paired singles by encoding (LLVM has no Gekko mnemonics): f3 = ps_mul f1,f2 / f3 = ps_sub f1,f2; ps0 read back as f3
static double ps_mul_(double a, double c) {
  register double fa __asm__("f1") = a; register double fc __asm__("f2") = c; register double fr __asm__("f3");
  __asm__ volatile(".long %3" : "=f"(fr) : "f"(fa), "f"(fc), "i"((4u << 26) | (3u << 21) | (1u << 16) | (2u << 6) | (25u << 1)));
  return fr;
}
static double ps_sub_(double a, double b) {
  register double fa __asm__("f1") = a; register double fb __asm__("f2") = b; register double fr __asm__("f3");
  __asm__ volatile(".long %3" : "=f"(fr) : "f"(fa), "f"(fb), "i"((4u << 26) | (3u << 21) | (1u << 16) | (2u << 11) | (20u << 1)));
  return fr;
}
static volatile u32 R[48];
void main_probe(void) {
  const u32 QP = 0x7FC00000, QN = 0xFFC00000, ONE = 0x3F800000, INF = 0x7F800000, Z = 0, NZ = 0x80000000;
  const double dONE = 1.0, dZ = 0.0, dINF = D(0x7FF0000000000000ull), dQN = D(0xFFF8000000000000ull), dQP = D(0x7FF8000000000000ull);
  int n = 0;
  R[n++] = H(frsqrte_(-1.0));                  // 0
  R[n++] = H(frsqrte_(dZ));                    // 1
  R[n++] = H(frsqrte_(-dZ));                   // 2
  R[n++] = H(frsqrte_(dQN));                   // 3
  R[n++] = B((float)fres_(dZ));                // 4  (fres is a single op: the f32 bits)
  R[n++] = B(fdivs_(F(ONE), F(Z)));            // 5
  R[n++] = B(fdivs_(F(INF), F(INF)));          // 6
  R[n++] = B(fdivs_(F(NZ), F(Z)));             // 7  -0/0
  R[n++] = H(fsub_(dINF, dINF));               // 8
  R[n++] = H(fmul_(dZ, dINF));                 // 9
  R[n++] = H(fdiv_(dZ, dZ));                   // 10
  R[n++] = H(fmadd_(dZ, dINF, dONE));          // 11
  R[n++] = B((float)frsp_(fdiv_(dZ, dZ)));     // 12 frsp of the double default NaN
  R[n++] = H(fsel_(dQN, 1.0, 2.0));            // 13 (1.0 -> 3FF00000, 2.0 -> 40000000)
  R[n++] = H(fsel_(-dZ, 1.0, 2.0));            // 14
  R[n++] = H(fnabs_(dQP));                     // 15
  R[n++] = H(fneg_(fsub_(dINF, dINF)));        // 16 a negated default NaN
  R[n++] = L(fctiwz_(dQN));                    // 17
  R[n++] = L(fctiwz_(dQP));                    // 18
  R[n++] = L(fctiwz_(1e10));                   // 19
  R[n++] = L(fctiwz_(-1e10));                  // 20
  { // 21..25 PSVECNormalize's scalar tail on a zero vector: sqsum 0
    float sq = F(Z);
    double est = frsqrte_(sq);
    float n0 = fmuls_((float)est, (float)est), n1 = fmuls_((float)est, 0.5f);
    float n2 = fnmsubs_(n0, sq, 3.0f), rs = fmuls_(n2, n1);
    R[n++] = B(n0); R[n++] = B(n1); R[n++] = B(n2); R[n++] = B(rs); R[n++] = B(fmuls_(F(NZ), rs));
  }
  R[n++] = B(fsubs_(F(QP), F(QN)));            // 26 (repeat of a nanprobe row, as a control)
  R[n++] = H(ps_mul_(dZ, dINF));               // 27
  R[n++] = H(ps_sub_(dINF, dINF));             // 28
  for (int i = 0; i < n; i++) OSReport("REF %d %08x\n", i, R[i]);
  OSReport("REF done\n");
  for (;;) { }
}
__attribute__((naked, section(".text.start"))) void _start(void) {
  // stack; MSR.FP; HID2.PSE (paired singles; SPR 920 bit 2)
  __asm__ volatile("lis 1,0x8170\n ori 1,1,0xff00\n mfmsr 3\n ori 3,3,0x2000\n mtmsr 3\n isync\n"
                   "mfspr 3,920\n oris 3,3,0x2000\n mtspr 920,3\n isync\n b main_probe\n");
}
