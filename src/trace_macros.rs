//! Variantes internas de trace que não perdem o evento `exit` em `?`/`return` antecipado.
//!
//! O macro público de `commons-auy` expande o corpo diretamente; um `return` ou `?` dentro do
//! bloco retorna da função externa e pula o evento de saída. As variantes abaixo isolam o corpo em
//! closure (sincrono) ou bloco assíncrono, preservando o par `enter`/`exit` em erro.

macro_rules! traced_sync {
    ($target:ident, $module:literal, $op:literal, $body:block) => {
        commons_auy::auy_trace_result!($target, $module, $op, { (|| $body)() })
    };
}

macro_rules! traced_async {
    ($target:ident, $module:literal, $op:literal, $body:block) => {
        commons_auy::auy_trace_result!($target, $module, $op, { async { $body }.await })
    };
}

macro_rules! traced_value_sync {
    ($target:ident, $module:literal, $op:literal, $body:block) => {
        commons_auy::auy_trace!($target, $module, $op, { (|| $body)() })
    };
}
