// Spot-check reference tables from NATIVE CoolProp (HEOS backend), in the same
// JSON schema as scripts/rust-port/heos-reference.mjs so that
// crates/heos/tests/common/mod.rs compares them with the same code and
// tolerances.  Used for fluids on which coolprop-wasm hangs or aborts
// (MethylOleate).
//
// Build/run (see heos-native-spot.sh): the CoolProp checkout must be commit
// a3c74302 built as a static library.
//
//   heos-native-spot <fluid>   > <fluid>.json
//
// Per fluid: trivial parameters; saturation (QT and PQ, Q = 0, 1, 0.4);
// pt (single-phase grid with PH derivatives); flash (HmassP, PSmass, PUmass,
// DmassT, DmassUmass round trips from every PT / two-phase state plus
// isobaric HmassP sweeps across the dome); helmholtz (DmassT points).
// A failed update is the row [pair, v1, v2, "E:<message>"]; a failed getter is
// the cell "E:<message>"; non-finite numbers are "NaN" / "Infinity" /
// "-Infinity".

#include "AbstractState.h"
#include "CoolProp.h"
#include <cmath>
#include <cstdio>
#include <functional>
#include <memory>
#include <string>
#include <utility>
#include <vector>

using namespace CoolProp;
using AS = AbstractState;
using Getter = std::function<double(AS&)>;
using Col = std::pair<std::string, Getter>;

static std::string fluid;

static std::string esc(const std::string& s) {
    std::string o;
    for (char c : s) {
        if (c == '"' || c == '\\') o += '\\';
        o += (c == '\n') ? ' ' : c;
    }
    return o;
}
static std::string num(double v) {
    if (std::isnan(v)) return "\"NaN\"";
    if (std::isinf(v)) return v > 0 ? "\"Infinity\"" : "\"-Infinity\"";
    char b[64];
    snprintf(b, sizeof b, "%.17g", v);
    return b;
}
static std::string cell(const Getter& g, AS& s) {
    try {
        return num(g(s));
    } catch (std::exception& e) {
        return "\"E:" + esc(e.what()) + "\"";
    }
}
static std::shared_ptr<AS> make() { return std::shared_ptr<AS>(AS::factory("HEOS", fluid)); }

static std::vector<Col> state_cols() {
    return {{"T", [](AS& s) { return s.T(); }},       {"P", [](AS& s) { return s.p(); }},
            {"Dmass", [](AS& s) { return s.rhomass(); }}, {"Hmass", [](AS& s) { return s.hmass(); }},
            {"Smass", [](AS& s) { return s.smass(); }},   {"Umass", [](AS& s) { return s.umass(); }},
            {"Q", [](AS& s) { return s.Q(); }},           {"phase", [](AS& s) { return (double)s.phase(); }}};
}
static std::vector<Col> prop_cols(bool with_cv_w) {
    std::vector<Col> c = {{"Cpmass", [](AS& s) { return s.cpmass(); }}};
    if (with_cv_w) {
        c.push_back({"Cvmass", [](AS& s) { return s.cvmass(); }});
        c.push_back({"speed_sound", [](AS& s) { return s.speed_sound(); }});
    }
    c.push_back({"viscosity", [](AS& s) { return s.viscosity(); }});
    c.push_back({"conductivity", [](AS& s) { return s.conductivity(); }});
    return c;
}
static std::vector<Col> ph_deriv_cols() {
    return {{"dDmass_dP_Hmass", [](AS& s) { return s.first_partial_deriv(iDmass, iP, iHmass); }},
            {"dDmass_dHmass_P", [](AS& s) { return s.first_partial_deriv(iDmass, iHmass, iP); }},
            {"dT_dP_Hmass", [](AS& s) { return s.first_partial_deriv(iT, iP, iHmass); }},
            {"dT_dHmass_P", [](AS& s) { return s.first_partial_deriv(iT, iHmass, iP); }},
            {"dCpmass_dP_Hmass", [](AS& s) { return s.first_partial_deriv(iCpmass, iP, iHmass); }},
            {"dCpmass_dHmass_P", [](AS& s) { return s.first_partial_deriv(iCpmass, iHmass, iP); }}};
}
static std::vector<Col> sat_cols() {
    return {{"dT_dP_sat", [](AS& s) { return s.first_saturation_deriv(iT, iP); }},
            {"dP_dT_sat", [](AS& s) { return s.first_saturation_deriv(iP, iT); }},
            {"dHmass_dP_sat", [](AS& s) { return s.first_saturation_deriv(iHmass, iP); }},
            {"dDmass_dP_sat", [](AS& s) { return s.first_saturation_deriv(iDmass, iP); }},
            {"dSmass_dP_sat", [](AS& s) { return s.first_saturation_deriv(iSmass, iP); }},
            {"surface_tension", [](AS& s) { return s.surface_tension(); }}};
}
static std::vector<Col> helm_cols() {
    return {{"tau", [](AS& s) { return s.tau(); }},
            {"delta", [](AS& s) { return s.delta(); }},
            {"alpha0", [](AS& s) { return s.alpha0(); }},
            {"dalpha0_dTau", [](AS& s) { return s.dalpha0_dTau(); }},
            {"dalpha0_dDelta", [](AS& s) { return s.dalpha0_dDelta(); }},
            {"d2alpha0_dTau2", [](AS& s) { return s.d2alpha0_dTau2(); }},
            {"d3alpha0_dTau3", [](AS& s) { return s.d3alpha0_dTau3(); }},
            {"alphar", [](AS& s) { return s.alphar(); }},
            {"dalphar_dDelta", [](AS& s) { return s.dalphar_dDelta(); }},
            {"dalphar_dTau", [](AS& s) { return s.dalphar_dTau(); }},
            {"d2alphar_dDelta2", [](AS& s) { return s.d2alphar_dDelta2(); }},
            {"d2alphar_dDelta_dTau", [](AS& s) { return s.d2alphar_dDelta_dTau(); }},
            {"d2alphar_dTau2", [](AS& s) { return s.d2alphar_dTau2(); }},
            {"d3alphar_dDelta3", [](AS& s) { return s.d3alphar_dDelta3(); }},
            {"d3alphar_dDelta2_dTau", [](AS& s) { return s.d3alphar_dDelta2_dTau(); }},
            {"d3alphar_dDelta_dTau2", [](AS& s) { return s.d3alphar_dDelta_dTau2(); }},
            {"d3alphar_dTau3", [](AS& s) { return s.d3alphar_dTau3(); }},
            {"d4alphar_dDelta4", [](AS& s) { return s.d4alphar_dDelta4(); }},
            {"d4alphar_dTau4", [](AS& s) { return s.d4alphar_dTau4(); }}};
}
static std::vector<Col> cat(std::vector<Col> a, const std::vector<Col>& b) {
    a.insert(a.end(), b.begin(), b.end());
    return a;
}

struct Table {
    std::string name;
    std::vector<Col> cols;
    std::vector<std::string> rows;  // serialized rows
    std::vector<std::vector<double>> numeric;  // per row: values of numeric cells (NaN if not number)
    std::vector<std::string> pair;
    std::vector<std::pair<double, double>> inputs;
};

// Runs one update on a fresh state; returns the serialized row, and fills the
// numeric values of the standard state columns (first 6 = T,P,D,H,S,U).
static std::vector<double> run(Table& t, const std::string& pairname, double v1, double v2) {
    auto s = make();
    std::string row = "[\"" + pairname + "\"," + num(v1) + "," + num(v2);
    std::vector<double> vals(t.cols.size(), NAN);
    try {
        s->update(get_input_pair_index(pairname + "_INPUTS"), v1, v2);
    } catch (std::exception& e) {
        row += ",\"E:" + esc(e.what()) + "\"]";
        t.rows.push_back(row);
        return {};
    }
    for (size_t i = 0; i < t.cols.size(); ++i) {
        row += "," + cell(t.cols[i].second, *s);
        try {
            vals[i] = t.cols[i].second(*s);
        } catch (...) {
        }
    }
    row += "]";
    t.rows.push_back(row);
    return vals;
}

static std::vector<double> linspace(double a, double b, int n) {
    std::vector<double> v;
    for (int i = 0; i < n; ++i) v.push_back(a + (b - a) * i / (n - 1));
    return v;
}

static void emit(const Table& t) {
    printf("\"%s\":{\"cols\":[\"pair\",\"v1\",\"v2\"", t.name.c_str());
    for (auto& c : t.cols) printf(",\"%s\"", c.first.c_str());
    printf("],\"rows\":[");
    for (size_t i = 0; i < t.rows.size(); ++i) printf("%s%s", i ? "," : "", t.rows[i].c_str());
    printf("]}");
}

int main(int argc, char** argv) {
    fluid = argv[1];
    auto s0 = make();
    double Tc = s0->T_critical(), pc = s0->p_critical();
    double Tmin = s0->trivial_keyed_output(iT_min), Tmax = s0->trivial_keyed_output(iT_max);
    double pmax = s0->trivial_keyed_output(iP_max), ptriple = s0->trivial_keyed_output(iP_triple);

    printf("{\"fluid\":\"%s\",\"coolprop\":\"native %s %s\",", fluid.c_str(), get_global_param_string("version").c_str(),
           get_global_param_string("gitrevision").c_str());
    printf("\"info\":{\"CAS\":\"%s\",\"aliases\":\"%s\",\"pure\":\"%s\"},", get_fluid_param_string(fluid, "CAS").c_str(),
           esc(get_fluid_param_string(fluid, "aliases")).c_str(), get_fluid_param_string(fluid, "pure").c_str());
    printf("\"trivial\":{\"T_critical\":%s,\"p_critical\":%s,\"rhomolar_critical\":%s,\"rhomass_critical\":%s,"
           "\"T_reducing\":%s,\"rhomolar_reducing\":%s,\"Tmin\":%s,\"Tmax\":%s,\"pmax\":%s,\"Ttriple\":%s,"
           "\"ptriple\":%s,\"molar_mass\":%s,\"gas_constant\":%s,\"acentric\":%s},",
           num(Tc).c_str(), num(pc).c_str(), num(s0->rhomolar_critical()).c_str(), num(s0->rhomass_critical()).c_str(),
           num(s0->T_reducing()).c_str(), num(s0->rhomolar_reducing()).c_str(), num(Tmin).c_str(), num(Tmax).c_str(),
           num(pmax).c_str(), num(s0->trivial_keyed_output(iT_triple)).c_str(), num(ptriple).c_str(),
           num(s0->molar_mass()).c_str(), num(s0->gas_constant()).c_str(), num(s0->acentric_factor()).c_str());
    // MethylOleate has no melting-line curve (checked by the comparison).
    std::string nomelt = "\"E:no melting line\"";
    printf("\"melting\":{\"limits\":{\"pmin\":%s,\"pmax\":%s,\"Tmin\":%s,\"Tmax\":%s},\"rows\":[]},", nomelt.c_str(),
           nomelt.c_str(), nomelt.c_str(), nomelt.c_str());

    // Saturation
    Table sat{"saturation", cat(cat(state_cols(), prop_cols(true)), sat_cols())};
    std::vector<double> psats;
    std::vector<double> satT;
    for (double f : {0.0005, 0.05, 0.2, 0.4, 0.6, 0.8, 0.9, 0.97, 0.995, 0.9999}) satT.push_back(Tmin + f * (Tc - Tmin));
    for (double T : satT)
        for (double Q : {0.0, 1.0, 0.4}) {
            auto v = run(sat, "QT", Q, T);
            if (Q == 0.0 && !v.empty() && std::isfinite(v[1])) psats.push_back(v[1]);
        }
    psats.push_back(0.999 * pc);
    for (double p : psats)
        for (double Q : {0.0, 1.0, 0.4}) run(sat, "PQ", p, Q);

    // Single-phase PT grid
    Table pt{"pt", cat(cat(state_cols(), prop_cols(true)), ph_deriv_cols())};
    std::vector<double> Tgrid, pgrid;
    for (double f : {0.02, 0.35, 0.7, 0.93}) Tgrid.push_back(Tmin + f * (Tc - Tmin));
    for (double f : {1.02, 1.3, 2.0})
        if (f * Tc < Tmax) Tgrid.push_back(f * Tc);
    Tgrid.push_back(0.97 * Tmax);
    pgrid.push_back(3 * ptriple);
    for (double f : {0.02, 0.3, 0.8, 1.05, 3.0}) pgrid.push_back(f * pc);
    pgrid.push_back(0.8 * std::min(pmax, 30 * pc));
    struct St { double T, p, D, h, s, u; };
    std::vector<St> sources;
    auto add_pt = [&](double p, double T) {
        auto v = run(pt, "PT", p, T);
        if (!v.empty() && std::isfinite(v[0])) sources.push_back({v[0], v[1], v[2], v[3], v[4], v[5]});
    };
    for (double T : Tgrid)
        for (double p : pgrid) add_pt(p, T);
    for (int i : {1, 4, 7}) {
        auto s = make();
        try {
            s->update(QT_INPUTS, 0, satT[i]);
        } catch (...) {
            continue;
        }
        double ps = s->p();
        for (double f : {0.9, 1.1}) add_pt(ps * f, satT[i]);
    }

    // Round-trip flashes
    Table fl{"flash", cat(cat(state_cols(), std::vector<Col>{prop_cols(true)[0]}),
                          cat(std::vector<Col>{prop_cols(true)[3], prop_cols(true)[4]}, ph_deriv_cols()))};
    // two-phase sources (Q = 0.4 saturation rows): recompute from fresh QT states
    for (double T : satT) {
        auto s = make();
        try {
            s->update(QT_INPUTS, 0.4, T);
            sources.push_back({s->T(), s->p(), s->rhomass(), s->hmass(), s->smass(), s->umass()});
        } catch (...) {
        }
    }
    for (auto& st : sources) {
        run(fl, "HmassP", st.h, st.p);
        run(fl, "PSmass", st.p, st.s);
        run(fl, "PUmass", st.p, st.u);
        run(fl, "DmassT", st.D, st.T);
        run(fl, "DmassUmass", st.D, st.u);
    }
    for (double fp : {0.05, 0.4, 0.9, 1.3}) {
        double p = fp * pc, hL = NAN, hV = NAN;
        auto h_at = [&](const char* pair, double a, double b) {
            auto s = make();
            try {
                s->update(get_input_pair_index(std::string(pair) + "_INPUTS"), a, b);
                return s->hmass();
            } catch (...) {
                return (double)NAN;
            }
        };
        if (fp < 1) {
            hL = h_at("PQ", p, 0);
            hV = h_at("PQ", p, 1);
        } else {
            hL = h_at("PT", p, 0.7 * Tc);
            hV = h_at("PT", p, 1.6 * Tc);
        }
        if (!std::isfinite(hL) || !std::isfinite(hV)) continue;
        double dh = hV - hL;
        for (double h : linspace(hL - 0.3 * dh, hV + 0.5 * dh, 13)) run(fl, "HmassP", h, p);
    }

    // Helmholtz derivatives
    Table hm{"helmholtz", helm_cols()};
    for (size_t i = 0; i < sources.size() && i < 60; i += 3) {
        if (sources[i].p > 0) run(hm, "DmassT", sources[i].D, sources[i].T);
    }

    printf("\"tables\":{");
    emit(sat);
    printf(",");
    emit(pt);
    printf(",");
    emit(fl);
    printf(",");
    emit(hm);
    printf("}}\n");
    return 0;
}
