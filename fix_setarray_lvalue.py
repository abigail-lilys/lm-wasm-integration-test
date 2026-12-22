from pathlib import Path

p = Path("src/vm_eval.rs")
s = p.read_text()

def replace_once(old, new, label):
    global s
    n = s.count(old)
    if n != 1:
        raise SystemExit(f"{label}: expected 1 match, got {n}")
    s = s.replace(old, new, 1)

# 1. SetArray must be dispatched before evaluating its destination variable.
replace_once(
"""    fn evaluate_entry(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let operands = self.evaluate_operands(&entry.operands)?;
""",
"""    fn evaluate_entry(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        if OpeDataType::from_byte(entry.type_id) == Some(OpeDataType::Func)
            && entry.func == Some(FUNC_SET_ARRAY)
        {
            return self.set_array(entry);
        }

        let operands = self.evaluate_operands(&entry.operands)?;
""",
"early SetArray dispatch",
)

# 2. Remove the old post-evaluation SetArray dispatch.
replace_once(
"""            Some(OpeDataType::Func) => {
                if entry.func == Some(FUNC_SET_ARRAY) {
                    self.set_array(entry, &operands)
                } else {
                    self.call_function(entry.func, &operands)
                }
            }
""",
"""            Some(OpeDataType::Func) => self.call_function(entry.func, &operands),
""",
"normal function dispatch",
)

# 3. Change the method signature and validate raw operands.
replace_once(
"""    fn set_array(&mut self, entry: &OpeData, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
        let function = FUNC_SET_ARRAY;

        if args.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable and at least one dimension",
                actual: args.len(),
            });
        }
""",
"""    fn set_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = FUNC_SET_ARRAY;

        if entry.operands.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable and at least one dimension",
                actual: entry.operands.len(),
            });
        }
""",
"SetArray signature",
)

# 4. Evaluate only dimensions; never read the destination as a value.
replace_once(
"""        let mut dimensions = Vec::with_capacity(args.len() - 1);
        let mut total = 1usize;

        for dimension in &args[1..] {
            let value = dimension.as_int()?;
            let size = usize::try_from(value).map_err(|_| EvalError::InvalidArrayIndex(value))?;

            total = total.checked_mul(size).ok_or(EvalError::IntegerOverflow)?;

            dimensions.push(size);
        }
""",
"""        let dimension_values = self.evaluate_operands(&entry.operands[1..])?;
        let mut dimensions = Vec::with_capacity(dimension_values.len());

        for dimension in &dimension_values {
            let value = dimension.as_int()?;
            let size = usize::try_from(value).map_err(|_| EvalError::InvalidArrayIndex(value))?;
            dimensions.push(size);
        }
""",
"SetArray dimension evaluation",
)

p.write_text(s)
print("SetArray lvalue dispatch fix applied.")
