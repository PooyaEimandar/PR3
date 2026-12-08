// Validate the returned walk, then prove its length independently. For each key
// collection order, flood only as far as the next new key, and memoize the suffix.
export function verifyRoute(map, route) {
    const cells = map.split("\n").map(row => [...row]);
    const tile = p => cells[p.y]?.[p.x];
    const offsets = { U: [0, -1], D: [0, 1], L: [-1, 0], R: [1, 0] };
    const key = c => "abcdef".includes(c);
    const bit = c => 1 << (c.toLowerCase().charCodeAt(0) - 97);
    const usable = (c, mask) => c !== undefined && c !== "#" && (!"ABCDEF".includes(c) || (mask & bit(c)));
    let start, all = 0;
    for (const [y, row] of cells.entries()) for (const [x, c] of row.entries()) {
        if (c === "@") start = { x, y };
        if (key(c)) all |= bit(c);
    }
    let pos = start, mask = 0;
    for (const step of route) {
        const direction = offsets[step];
        if (!direction) throw Error("Unknown move");
        pos = { x: pos.x + direction[0], y: pos.y + direction[1] };
        const c = tile(pos);
        if (!usable(c, mask)) throw Error("Route crosses a wall or a locked door");
        if (key(c)) mask |= bit(c);
    }
    if (mask !== all || tile(pos) !== "!") throw Error("Walk did not finish with all keys");
    const memo = new Map();
    function shortest(from, held) {
        const id = [from.x, from.y, held].join(",");
        if (memo.has(id)) return memo.get(id);
        let best = Infinity;
        const queue = [{ ...from, distance: 0 }], seen = new Set([from.x + ":" + from.y]);
        for (let i = 0; i < queue.length; i++) {
            const here = queue[i], cell = tile(here);
            if (cell === "!" && held === all) {
                best = Math.min(best, here.distance);
                break;
            }
            if (key(cell) && !(held & bit(cell))) {
                best = Math.min(best, here.distance + shortest(here, held | bit(cell)));
                continue;
            }
            for (const [dx, dy] of Object.values(offsets)) {
                const next = { x: here.x + dx, y: here.y + dy, distance: here.distance + 1 };
                const coord = next.x + ":" + next.y;
                if (!seen.has(coord) && usable(tile(next), held)) {
                    seen.add(coord);
                    queue.push(next);
                }
            }
        }
        memo.set(id, best);
        return best;
    }
    const optimal = shortest(start, 0);
    if (route.length !== optimal) throw Error("Shortest length is " + optimal + ", got " + route.length);
    return optimal;
}
