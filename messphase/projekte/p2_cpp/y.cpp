#include <stdexcept>
#include <string>
#include "p2.hpp"

namespace {
struct Registrierung {
    int n = 0;
    Registrierung() { n = 17; }   // statischer Konstruktor
};
Registrierung reg;

struct Quadrat : Form {
    double a;
    explicit Quadrat(double s) : a(s) {}
    std::string name() const override { return "quadrat"; }
    double flaeche() const override { return a * a; }
};
}  // namespace

int p2_registriert() { return reg.n; }

void p2_werfen(int n)
{
    if (n > 2) throw std::runtime_error("zu gross " + std::to_string(n));
}

long p2_arbeit(int i)
{
    long s = 0;
    for (long k = 0; k < 100000; ++k) s += (k * (i + 1)) % 7;
    return s;
}

std::unique_ptr<Form> p2_form(double s) { return std::make_unique<Quadrat>(s); }
