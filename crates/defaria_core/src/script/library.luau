-- Wraps the library functions that could do far more work in one step than
-- what they're given would suggest, so that no library function does
-- between two steps more than goes with the size of its input or output.
-- Each either costs steps for its worst case before it starts, or works
-- through functions of ours: Luau counts a call of a function written in
-- Luau as a step, whoever calls it, but not one library function calling
-- another. They're wrapped here rather than in Rust so that what's raised
-- passes through as it was. (Compiled with no line numbers, so an error's
-- line is that of the script that called.)
local search_steps, sort_steps, text_steps, is_library, SHORT = ...

-- What a library function calls back, made to count a step each time.
local function counted(callback)
	if type(callback) == "function" and is_library(callback) then
		return function(...)
			return callback(...)
		end
	end
	return callback
end

-- Long text, or a long set in a pattern, may be gone through afresh at
-- each place in the text searched.
for _, name in { "find", "match", "gmatch", "gsub", "split" } do
	local search = string[name]
	string[name] = function(text, pattern, ...)
		if type(pattern) == "string" and #pattern > SHORT then
			search_steps(name, text, pattern, ...)
		end
		return search(text, pattern, ...)
	end
end

-- Sorting compares each entry many times, and an entry may be long text or
-- have a `__lt`. Long lists of only numbers and short text are charged for
-- it all at once, as that's much quicker.
local sort = table.sort
local function before(a, b)
	local kind = type(a)
	if kind ~= type(b) or kind == "nil" then
		-- (Said here, as Luau would say it was at line 0 of this.)
		error("attempt to compare " .. typeof(a) .. " < " .. typeof(b), 0)
	elseif kind == "number" or kind == "string" or rawequal(a, b) then
		return a < b
	end
	-- Luau's own sort compares these once, swapping them if `a < b`, and
	-- says so itself if they can't be.
	local pair = { b, a }
	sort(pair)
	return rawequal(pair[1], a)
end
function table.sort(list, order)
	if order ~= nil then
		order = counted(order)
	elseif type(list) ~= "table" or rawlen(list) <= SHORT or not sort_steps(list) then
		order = before
	end
	return sort(list, order)
end

for _, name in { "foreach", "foreachi" } do
	local each = table[name]
	table[name] = function(list, callback)
		return each(list, counted(callback))
	end
end

-- These go through a whole table, and may be another's metamethod, called
-- for each of its entries.
for _, name in { "find", "concat", "clone", "maxn", "clear", "unpack" } do
	table[name] = counted(table[name])
end
unpack = table.unpack

-- Moving gaps to where a table has no entries may lay out all of it afresh
-- for each, so those moves are a loop's steps. One within what a table
-- lists, or on from its end, only copies.
local function whole(value)
	local n = tonumber(value)
	if n == nil then
		return value
	elseif n ~= n then
		return 0
	end
	return math.clamp(if n < 0 then math.ceil(n) else math.floor(n), -2 ^ 31, 2 ^ 31 - 1)
end
local move = table.move
function table.move(from, first, last, to, into)
	local target = if into == nil then from else into
	if
		type(from) ~= "table"
		or type(target) ~= "table"
		or (type(to) == "number" and to >= 1 and to <= rawlen(target) + 1)
	then
		return move(from, first, last, to, into)
	end
	first, last, to = whole(first), whole(last), whole(to)
	if
		type(first) ~= "number"
		or type(last) ~= "number"
		or type(to) ~= "number"
		or last - first < SHORT
		-- (More than a table has room for, which is an error.)
		or first <= 0 and last - first >= 2 ^ 31 - 1
		or to + (last - first) > 2 ^ 31 - 1
	then
		return move(from, first, last, to, into)
	end
	if target ~= from or to > last or to <= first then
		for i = 0, last - first do
			rawset(target, to + i, rawget(from, first + i))
		end
	else
		for i = last - first, 0, -1 do
			rawset(target, to + i, rawget(from, first + i))
		end
	end
	return target
end

-- These read a number from each piece of text they're given, which may be
-- the same long one thousands of times.
for library, names in
	{
		[math] = { "max", "min" },
		[bit32] = { "band", "bor", "bxor", "btest" },
		[string] = { "char", "format", "pack" },
		[utf8 or {}] = { "char" },
	}
do
	for _, name in names do
		local convert = library[name]
		if convert then
			library[name] = function(...)
				if select("#", ...) > SHORT then
					text_steps(...)
				end
				return convert(...)
			end
		end
	end
end
