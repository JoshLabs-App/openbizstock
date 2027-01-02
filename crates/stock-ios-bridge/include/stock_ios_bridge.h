#ifndef STOCK_IOS_BRIDGE_H
#define STOCK_IOS_BRIDGE_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
int32_t obs_start_server(const char *db_path, uint16_t port);
#ifdef __cplusplus
}
#endif
#endif
