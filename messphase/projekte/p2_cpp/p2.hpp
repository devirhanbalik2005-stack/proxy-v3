#pragma once
#include <memory>
#include <string>
struct Form {
    virtual ~Form() = default;
    virtual std::string name() const = 0;
    virtual double flaeche() const = 0;
};
int p2_registriert();
void p2_werfen(int n);
long p2_arbeit(int i);
std::unique_ptr<Form> p2_form(double s);
