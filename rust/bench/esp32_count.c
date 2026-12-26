#include <inttypes.h>
#include <qemu-plugin.h>
#include <stdio.h>
#include <string.h>

QEMU_PLUGIN_EXPORT int qemu_plugin_version = QEMU_PLUGIN_VERSION;

static uint64_t executed;

static bool is_final_loop(const struct qemu_plugin_insn *insn)
{
	static const uint8_t riscv[2] = {0x01, 0xa0}, xtensa[3] = {0x06, 0xff, 0xff};
	uint8_t code[4];
	size_t size = qemu_plugin_insn_data(insn, code, sizeof code);
	return (size == 2 && !memcmp(code, riscv, 2)) || (size == 3 && !memcmp(code, xtensa, 3));
}

static void count(unsigned int cpu, void *unused)
{
	(void)cpu, (void)unused;
	__atomic_fetch_add(&executed, 1, __ATOMIC_RELAXED);
}

static void translate(qemu_plugin_id_t id, struct qemu_plugin_tb *block)
{
	(void)id;
	for (size_t i = 0; i < qemu_plugin_tb_n_insns(block); i++) {
		struct qemu_plugin_insn *insn = qemu_plugin_tb_get_insn(block, i);
		if (!is_final_loop(insn))
			qemu_plugin_register_vcpu_insn_exec_cb(insn, count, QEMU_PLUGIN_CB_NO_REGS, NULL);
	}
}

static void report(qemu_plugin_id_t id, void *unused)
{
	(void)id, (void)unused;
	fprintf(stderr, "instructions: %" PRIu64 "\n", executed);
}

QEMU_PLUGIN_EXPORT int qemu_plugin_install(qemu_plugin_id_t id, const qemu_info_t *info, int argc, char **argv)
{
	(void)info, (void)argc, (void)argv;
	qemu_plugin_register_vcpu_tb_trans_cb(id, translate);
	qemu_plugin_register_atexit_cb(id, report, NULL);
	return 0;
}
