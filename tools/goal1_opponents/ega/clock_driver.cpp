// SPDX-License-Identifier: GPL-3.0-or-later
// Protocol transport for the pinned upstream console. No search/ordering changes.
#define main egaroucid_stock_console_main
#include "Egaroucid_for_Console.cpp"
#undef main
#include <charconv>

int main(int argc, char** argv) {
    // Never accept arbitrary strength settings on a rated configuration.
    if (argc != 3 || std::string(argv[1]) != "-thread" ||
            (std::string(argv[2]) != "1" && std::string(argv[2]) != "2" && std::string(argv[2]) != "4")) return 64;
    const auto bin = get_binary_path();
    auto opts = get_options(get_commandline_options(argc, argv), bin);
    opts.nobook = true;
    opts.ponder = false;
    opts.noautopass = true;
    opts.quiet = true;
    opts.time_allocated_seconds = 1;  // Enables timed path; both banks replaced on EVERY turn.
    State st;
    Board_info game;
    init_console(opts, bin);
    init_board(&game, &opts, &st);
    std::cout << "ready goal1-ega-ms-v2 " << opts.n_threads << " " << EGAROUCID_VERSION << std::endl;
    std::string line;
    while (std::getline(std::cin, line)) {
        std::istringstream in(line);
        std::string id, ms_text, cells, side, extra;
        if (!(in >> id >> ms_text >> cells >> side) || in >> extra ||
            id.empty() || (id != "setup" && id.find_first_not_of("0123456789") != std::string::npos) ||
            cells.size() != 64 || cells.find_first_not_of("-XO") != std::string::npos ||
            (side != "X" && side != "O")) return 65;
        uint64_t ms = 0;
        auto parsed = std::from_chars(ms_text.data(), ms_text.data()+ms_text.size(), ms);
        if (parsed.ec != std::errc{} || parsed.ptr != ms_text.data()+ms_text.size()) return 65;
        // setup 0 is a position-only synchronization, never a search.
        // An unrepresentable decision budget must never reach stock time management.
        if (id != "setup" && ms == 0) return 65;
        setboard(&game, &opts, &st, cells + " " + side);
        if (game.board.to_str(game.player) != cells + " " + side) return 65;
        if (id == "setup") { std::cout << "setup " << game.board.to_str(game.player) << std::endl; continue; }
        if (game.board.is_end()) return 65;
        st.remaining_time_msec_black = (game.player == BLACK ? ms : 0);
        st.remaining_time_msec_white = (game.player == WHITE ? ms : 0);
        const auto actual = (game.player == BLACK ? st.remaining_time_msec_black : st.remaining_time_msec_white);
        const auto result = go_noprint(&game, &opts, &st);
        if (result.policy != MOVE_PASS && !is_valid_policy(result.policy)) return 66;
        const auto move = result.policy == MOVE_PASS ? std::string("pass") : idx_to_coord(result.policy);
        std::cout << id << ' ' << actual << ' ' << move << std::endl;
    }
    return std::cin.eof() ? 0 : 74;
}
