// Messphase: C++-Projekt (Ausnahmen ueber Uebersetzungseinheiten, statische Konstruktoren, Threads).
#include <iostream>
#include <map>
#include <memory>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>
#include "p2.hpp"

int main()
{
    std::cout << "registriert " << p2_registriert() << "\n";
    try {
        p2_werfen(3);
    } catch (const std::runtime_error &e) {
        std::cout << "gefangen " << e.what() << "\n";
    }
    std::vector<std::thread> t;
    std::vector<long> erg(4, 0);
    for (int i = 0; i < 4; ++i) {
        t.emplace_back([&erg, i] { erg[i] = p2_arbeit(i); });
    }
    for (auto &x : t) x.join();
    long s = 0;
    for (long v : erg) s += v;
    std::cout << "threads " << s << "\n";
    std::unique_ptr<Form> f = p2_form(2);
    std::cout << "form " << f->name() << " " << f->flaeche() << "\n";
    std::map<std::string, int> m{{"a", 1}, {"b", 2}};
    std::cout << "map " << m.size() << "\n";
    return 0;
}
